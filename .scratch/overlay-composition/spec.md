# 全屏 Overlay 阶段 1 规格（每 Space 一个 Floating 交互层）

> **Status:** `accepted`（owner 已拍板方向；§9 的开放问题需在对应票开工前确认）
> **来源:** `.scratch/overlay-composition/research.md`（2026-11-24，macOS 27 一次性原型 + 仓库代码索引）与 owner 决定（2026-11-24）
> **范围:** 阶段 1（上层 T 层）。阶段 2（下层 B 层 / 焦点底板合并）不在本规格内。

## 1. 问题陈述

今天每个可交互把手都是一个独立 AppKit 窗口：Split Handle 按边界一个、Slot Drag Handle 按 Space 一个、Slot Drag 的源/目标轮廓每次拖动创建/销毁最多 L 个窗口。研究测得窗口创建约 2.17 ms/个，而单独一个 CALayer 约 1.7 µs/个；拓扑变化与拖动首帧因此产生可感知的 churn。它们还必须都在 `Floating` 层，无法与 `BelowNormal` 的焦点底板合并成一个窗口。

阶段 1 把 `Floating` 层的内容合并成**每 Space 一个全屏非激活 panel**：一个窗口、N 个 CALayer。窗口的输入形状（input shape）只覆盖可交互把手；形状之外的所有像素对 WindowServer 透明，点击落到下面的真实窗口。

## 2. 已定决策（owner，2026-11-24）

1. 接受私有 API：`SLSSetWindowEventShape` + `CGSNewRegionWithRect` / `CGSUnionRegionWithRect`。研究已在 macOS 27 实测；仓库已有 SkyLight 私有层与「探测 / readback / 降级」政策。
2. 先做阶段 1：每 Space 一个 `Floating` 全屏 overlay，承载 Split Handle、Slot Drag Handle、拖动源/目标轮廓、最大化边框。
3. 焦点底板（`BelowNormal`）暂不动，继续用今天每 Space 的小窗口；阶段 2 等 backdrop-states 落地后再合并 B 层。
4. 不采用单窗口画全部、全局 `CanJoinAllSpaces` 窗口、`NSView.hitTest` 返回 nil、动态整窗 `ignoresMouseEvents` 或 `CGEventTap` 重投作为主方案（理由见研究 §3、§10）。
5. 不做长期运行时 A/B fallback；能力在一次启动时决定，回滚靠 revert 提交或组合根替换。
6. 视觉常量继续由 `spool-domain::presentation` 拥有；平台只做映射。

## 3. 外部前置：backdrop-states

阶段 1 的实现排在 `.scratch/backdrop-states` 的 02–04 合入集成分支之后，backdrop-states 自己的 05（文档收尾）可与本 feature 并行。原因是这几票会改变阶段 1 要迁移的对象：

- 02 让拖动源/目标/悬停状态走 `BackdropPresenting`，退役 `SlotDragFeedback` 独立轮廓窗口；
- 03 增加 `splitResize` 底板面（B 层，不在阶段 1 迁移范围）；
- 04 增加 `maximized` 面，ADR-0029 已把它定为 `Floating`、纯边框。

因此阶段 1 必须消费合并后的 `BackdropPresenting` 面，不得重新引入 `SlotDragFeedbackWindow`，也不得为同一状态同时保留两套窗口。若 backdrop-states 最终把拖动状态留在 `BelowNormal`，见开放问题 Q1/Q2。

## 4. 目标形态

```
每个 Known Space（owner display）
├── B 层：焦点底板（阶段 2 才合并；阶段 1 保持今天的每 Space 小窗口）
│   └── NSVisualEffectView / BelowNormal(1) / 只画 focus
└── T 层：Interaction Overlay（本规格）
    ├── NSPanel, borderless | NonactivatingPanel, level = Floating
    ├── frame = display.frame（全屏；不是 visible_frame）
    ├── collectionBehavior = Transient | IgnoresCycle（不加入所有 Space）
    ├── ignoresMouseEvents = false
    ├── input shape = union(当前 Space 所有可交互把手矩形)   ← 私有 API
    └── 一个 layer-backed content view
        ├── Split Handle pills（每个可调边界一个 CALayer）
        ├── Slot Drag Handle pill（CALayer）
        ├── 拖动源 / 目标 / 悬停轮廓（CALayer，纯绘制）
        └── 最大化边框（CALayer，纯绘制）
```

要点：

- **按 Space，不按屏**。每个 Space 用其唯一 owner display 的 `display.frame`；同一 Space 出现在多个显示器数据中时仍只呈现一套几何。
- **overlay 不按焦点窗口创建**。焦点只决定 Slot Drag Handle 的位置和哪些边界存在；焦点切换不产生窗口 churn。
- **纯绘制不进入 input shape**。拖动轮廓与最大化边框必须整块穿透。
- **窗口常驻**。没有把手、暂停或切走时不销毁 overlay；切回同一 Space 不重建。

## 5. seam 与模块边界

- `InteractionPresenting`（domain port）保持签名不变；daemon 调用点不变。把「N 个窗口」换成「1 个窗口 + N 个 layer」是平台实现替换，不是接口替换。
- 新的全屏窗口、layer host、坐标转换、input shape 封装是 `spool-platform` 内部的 **internal seam**，不是 trait：只有一个 adapter，按「一个 adapter 意味着假想的 seam」原则不引入 trait。
- 纯函数（窗口局部矩形、可交互矩形并集、`y` 翻转）必须可单元测试；它们不依赖 AppKit 运行时。
- 私有 SkyLight 调用只能出现在 `spool-platform`；Apple token 与 `unsafe` 的隔离由 `scripts/check-workspace` 强制。新模块默认 `pub(crate)`；若引入 `pub` item，必须在同一提交更新 `PUBLIC_FILE_ALLOWLIST` 或公开 façade。
- 视觉常量继续从 `spool-domain::presentation` 取；`scripts/check-workspace` 禁止在平台层硬编码产品视觉 token。
- 诊断契约需要从「每个把手一个窗口」演进为「每 Space 一个窗口 + N 个 layer + input shape 矩形」；这会同时影响 system probe 与测试账本，由对应票在同一提交更新。

## 6. 输入形状不变量

这是本方案最重要的正确性约束。

1. **坐标空间**：input shape 使用窗口局部、左上原点、points、`y` 向下。engine 的 `Rect` 是全局左上原点；二者只差 `display.frame.origin` 平移，**不需要 y 翻转**。layer frame 另按 AppKit 左下原点转换，或统一在 flipped content view 中处理。
2. **永远等于可交互把手的并集**：只包含 Split Handle 与 Slot Drag Handle 的命中矩形。拖动轮廓、最大化边框、焦点底板、stand-in 永不进入 shape。
3. **空形状 = 整窗穿透**：没有把手时设置空 region；窗口覆盖区域内的点击落到下面的 app。
4. **不允许过期形状**：每次改变 placement / handle 的呈现 pass 必须同时更新 shape；任何时刻 shape 的每个矩形都必须来自同一趟布局的可交互 handle 矩形。绝不能停留在上一次布局的更大矩形。
5. **拖动期间**：窗口已经持有手势；shape 保持在拖动开始时的并集，不因指针离开把手而缩小或清空，确保 drag/up 不丢。拖动结束后按新布局立即重算（具体策略见 Q5）。
6. **Space 切换**：切换由 macOS 隐藏/显示，daemon 不 `orderOut`。该 Space 每次重新可见后的第一趟必须重算 shape；`RM-INPUT-003` 必须在真机确认 Space 来回后「把手仍可点、非把手仍穿透」。
7. **显示变化**：owner display 变化或分辨率/scale 变化后，先移动/resize 窗口，再用新布局重算 shape；不能沿用旧坐标。
8. **指针监视器**：全局 pointer monitor 保持 observe-only，不消费、不改写、不重放事件；cursor 仍可由全局 pointer 与把手命中共同驱动。

## 7. 绘制与坐标

- 一个 layer-backed content view，多个 plain `CALayer`；继续用 `backgroundColor` / `borderColor` / `cornerRadius`，不需要 `CAShapeLayer`（避免 2x 下 `contentsScale` 问题）。
- 圆角、透明度、颜色全部来自现有 presentation spec；默认观感与今天逐像素一致。窗口无阴影（`hasShadow = false`），未来需要阴影时用 layer 阴影而不是窗口阴影。
- Retina：plain CALayer 的边框/圆角自动按 backing scale 渲染；坐标一律 points。
- 多显示器：layer 属于窗口，scale 由窗口所在 display 决定；跨屏只需换 `display.frame`，不按 scale 改坐标。
- 共用纯函数 `window_local_rect(engine_rect, display_frame)`；测试覆盖主屏/副屏 origin、菜单栏 offset、1x/2x、窗口 `display.frame` 与 `visible_frame` 的差异。

## 8. 生命周期

| 事件 | 阶段 1 行为 |
| --- | --- |
| Space 第一次可见 | 创建该 Space 的 T overlay；`orderFrontRegardless` 决定 Space 归属 |
| 布局变化（split/close/resize） | 只增删/移动 CALayer，不创建/销毁窗口 |
| Slot Drag 开始/移动/结束 | 只更新 CALayer，零窗口 churn |
| 切换 Space | macOS 隐藏/显示；daemon 不 `orderOut`、不销毁；切回直接复用 |
| 无把手 / tiling off / Stage Manager 暂停 | 清空 layer + 空 shape；窗口是否 `orderOut` 见 Q3 |
| Space 不再 Known / daemon 停止 | 按 Known Space 集合退休并销毁 |
| 显示器拓扑变化 | `setFrame` 到新 owner display + 重算 shape |

## 9. 开放问题（开工前需 owner 确认）

- **Q1 拖动源/目标轮廓的层归属。** 本任务要求它们在 T 层（`Floating`）；ADR-0029 把三种拖动状态画在 `BelowNormal(1)` 的 B 层。研究 §4.2 认为两者可以并存（几何/颜色/状态模型合并，层留在 T）。需要确认：阶段 1 是否把它们移到 T 层；若保留 B 层，04 票范围缩小为最大化边框。
- **Q2 Floating 面如何进入 T 层。** backdrop-states 的 `BackdropPresenting` 一次提交一组面，层级由 presentation spec 按状态决定。可选：(a) 组合根同时持有 B 呈现器与 T 呈现器，按解析出的 level 分派，domain/daemon 不变；(b) 给 `BackdropSurface` 增加 level 字段，由 daemon 分组；(c) 不迁移 Floating 面，只迁移把手，最大化边框继续用独立窗口。研究推荐 (a)。
- **Q3 无把手/暂停时 resident 还是 orderOut。** 研究推荐 resident（清空 layer + 空 shape，避免重建空白期），代价是空 shape 的全屏窗口仍占一个 surface。需要确认。
- **Q4 私有 API 不可用时的产品行为。** `fail closed`（没有 overlay）还是退回每窗口把手（保留第二套 presenter，启动时一次性选择）。研究推荐 fail closed + 诊断；AGENTS 反对长期运行时双实现。需要确认。
- **Q5 拖动期间 shape 策略。** 推荐保持拖动开始时的并集（窗口已持有手势）；另一种是置空以强调穿透。置空是否会丢失 drag/up 需要真机验证，默认不采用。
- **Q6 常驻全屏 surface 的内存预算。** 1470×956@2x 约 21 MiB/层/Space，6K 约 78 MiB/层/Space；K 个已访问 Space 的 T 层约为 K 倍。需要确认是否接受；若不接受，T 层只能为可见 Space 保留并在离开时 `orderOut`，会部分退回 ADR-0028 想消除的重建空白期。
- **Q7 形状是否随指针位置动态开关。** 任务措辞是「指针在 handle 上时启用命中矩形并集，其余区域空形状」。本研究与默认实现把它理解为**静态并集**：shape 始终等于当前 Space 的可交互把手并集，指针位置不改变 shape；形状外自然穿透。若改成按指针位置动态切换整窗接收状态，会回到研究 §3.5 的竞态问题。需要确认是否接受静态并集。

## 10. 票与依赖图

```
EXT = backdrop-states 02–04 合入集成分支

EXT ── 01 ── 02 ─┬─ 03 ─┐
                 └─ 04 ─┴─ 05 ── 06
                     ↑
                另需 Q1/Q2
```

| # | 一句话 |
| --- | --- |
| 01 | 在 `spool-platform` 内建立私有输入形状的能力探测与安全封装，并提供窗口局部坐标与矩形并集的纯函数。 |
| 02 | 每个 Space 一个 Floating 全屏 overlay，先把 Slot Drag Handle 迁进去，用 input shape 做到把手可点、其余穿透。 |
| 03 | 把所有 Split Handle 迁入 overlay，input shape 扩展为全部可交互把手的并集，布局变化只增删 layer。 |
| 04 | 把拖动源/目标轮廓与最大化边框作为纯绘制 layer 迁入 overlay，且永不进入 input shape。 |
| 05 | 锁定 overlay 的常驻生命周期、Space 切换/暂停/显示变化后的形状重算，以及诊断与 probe 契约。 |
| 06 | 在真机登记并执行 `RM-INPUT-003` / `RM-VISUAL-006`，验证 Space 切换、Mission Control、Stage Manager、原生全屏、多显示器与显存。 |

01 与 backdrop-states 没有文件重叠，可以在其合入前并行开发；但按 owner 的排序要求，阶段 1 的实现提交不得早于 EXT 合入。02–05 依赖 EXT；04 还依赖 Q1/Q2 的答复。

## 11. 测试与证据策略

- 纯函数、能力探测、窗口属性与 presenter 调用序列用相关 crate 的确定性测试；不为假 AppKit 行为写“通过”的视觉断言。
- 真实穿透、Space 切换、Mission Control/Stage Manager/原生全屏、多显示器与显存只能在真机证明，统一登记到 06 的 `RM-INPUT-003` / `RM-VISUAL-006`；未运行的真实系统行为保持 `待人工验收` / `BLOCKED`。
- 证据 JSON 放在本 feature 目录（`.scratch/overlay-composition/`），符合 `spool-feature-evidence-v1`；`Requires` 非 `none` 的 ticket 在 resolved 时必须声明 `Evidence:`。
- 删除、合并或改名测试时，在同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml`，写明可执行替代 evidence。
- 真机 case 的登记必须发生在产生证据的 runtime commit 中；纯文档提交不能事后补 case 定义。

## 12. 不在范围内

- 阶段 2：B 层合并、焦点底板改成每 Space 一个全屏窗口。
- `splitResize` 底板面、焦点/拖动/最大化状态的视觉与配置（由 backdrop-states 拥有）。
- Stand-In 合成、截图内容进入 overlay。
- `CGEventTap` 消费/重投、动态整窗 `ignoresMouseEvents`、全局 `CanJoinAllSpaces` 窗口。
- 改变 Slot Drag / Split Handle / Maximize 的领域语义、优先级、几何算法或配置面。
- 新增 IPC/RPC、用户配置项或 Swift App 业务逻辑。
