# Grill Round 1 — 替身统一走截图，图标只作徽标

> 技能：`w-grill-with-docs`（grilling + domain-modeling）
> 状态：用户已逐条拍板，以下为最终决定，不再重问。
> 依据：替身现状勘察（Snapshot Proxy / Icon-Only Proxy 两层结构、`icon_frame` 历史提交 `8c93bba7` 与删除它的 `67864fc6`）、`.scratch/layout-core/spec.md` §3.3/§3.4、`.scratch/architecture-reset/spec.md` §35/§154 与 issue 05、`GLOSSARY.md` 四态渲染、`RM-CAPTURE-001` 与 system probe 断言。

## 已定决策（用户拍板，不得自行更改）

### 1. 统一范围：所有代理态一律走截图

删除 `IconOnlyProxy` 这个渲染态，`WindowTileState` 由四态改为三态（Normal / Centered / Snapshot Proxy）。小容器也走 Snapshot Proxy，也注册截图任务。`LayoutEffect::IconProxy` 随之取消。

### 2. 徽标（badge）：所有替身都带应用图标

用户认可「图标叠在截图上」是有意的：它标明这是替身窗口。所以 `icon_view` 在所有替身上都可见、叠在截图之上（现有 subview 次序已经是 snapshot 在下、icon 在上，保留）。

### 3. 徽标几何：居中定比小徽标，上限 48pt

恢复 commit `8c93bba7` 里被 `67864fc6` 删掉的那套 `icon_frame`：边长 = `min(w,h) * icon_side_fraction(0.4)`，不超过 `icon_max_side(48pt)`，在替身正中。**不要**用 `67864fc6` 之后那个铺满 bounds 的版本。

### 4. 无截图时的内容：有旧帧留旧帧，否则仅徽标

沿用现有 `Snapshot(None)` 语义（保留上一帧；没有上一帧就是毛玻璃底板 + 居中徽标）。永远不出现全空白替身。

### 5. 截图开销：接受

所有替身按现有 `snapshotRefreshIntervalMs`（默认 500ms）统一节流，不额外降频。

### 6. 权限被拒 / 抓取失败：并入「无截图」路径

不再单独降级成一种渲染态：`PermissionDenied` 时保持无截图内容（留旧帧或仅徽标），并记诊断；不引入新的用户可见状态。持续失败也不需要另一套渲染。

### 7. 配置项 `iconOnlyThreshold`：删除

从 `LayoutConfig`、config 解析、README 配置表、GLOSSARY、相关测试里移除。用户既有 `config.lua` 里残留这个全局变量应静默忽略（现有解析器对未知全局就是忽略，加一条测试固定它）。

### 8. 文档同步

GLOSSARY 的四态改成三态，并新增「Stand-In Badge（替身徽标）」术语；ADR-0002 中「四态降级」的列举要按新模型修订（其主论点「几何不因窗口约束扭曲」不变）；ADR-0024 的后果段里「放弃重建时保留 `IconOnly` 占位」改为「保留无截图的 Snapshot 占位（含徽标）」；`RM-CAPTURE-001` 与 system probe 里对 Icon-Only 的断言同步修订（probe 是代码，写在 ticket 验收项里，文档这轮只改 `docs/agents/real-machine-regression.md` 的文字）；`.scratch/layout-core/spec.md` 的 §3.3/§3.4 加一条「已由 ADR-0025 取代」的注记，不重写历史。

### 9. 新 ADR：ADR-0025

记录「替身统一走截图、图标只作徽标」：三条成立（难以逆转——四态枚举与配置项被移除；脱离上下文意外——读者会问为什么不做纯图标态；确有取舍——纯图标态省开销且曾是显式设计）。必须写清被否决的备选：保留 Icon-Only 离线态（否决理由：用户要求统一为有截图，且小容器截图观感优先）、把徽标做成可选配置（否决：不做新配置项）。并交叉引用 ADR-0002、ADR-0021、ADR-0024。

## 现状依据（grilling 输入）

- **两层替身窗口**：Snapshot Proxy 由 `WindowTileState::SnapshotProxy` 与 `LayoutEffect::SnapshotProxy` 表达，容器 ≥ 200×150 时触发，呈现截图；Icon-Only Proxy 由 `WindowTileState::IconOnlyProxy` 与 `LayoutEffect::IconProxy` 表达，容器 < 200×150 时触发，`present(IconOnly)` 且注销截图目标；两者共用同一个 Overflow Proxy Window 载体。
- **第三处「无截图」入口**：截图权限被拒时后台 `PermissionDenied`，daemon 把已 present 的代理原地改成 `IconOnly`。
- **当初分层的理由**：`.scratch/layout-core/spec.md` §3.4 明写小容器「不再消耗截图开销」，属性能取舍；`.scratch/architecture-reset/spec.md` §154 与 issue 05 要求缺屏幕录制权限时降级为纯图标态并报错，属权限降级契约；`GLOSSARY.md` 已把两者写成领域术语。
- **徽标几何的历史**：`8c93bba7` 引入居中定比 `icon_frame`（`min(w,h)*0.4`，上限 48pt）；`67864fc6` 把它替换为铺满 bounds，本次要求恢复前者。

## 术语

- `GLOSSARY.md` 的「四态渲染（Four-State Rendering）」改为「三态渲染（Three-State Rendering）」。
- 新增「Stand-In Badge（替身徽标）」：所有替身窗口都叠加的应用图标，位于替身正中，边长按容器短边的 0.4 定比且不超过 48pt，用来标明该窗口是替身而非真实窗口。
- 「Pending Re-create」等 standin-space 内部状态不在此列。
