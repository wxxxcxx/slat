# 全屏往返列宽保留 / Bar 概览隐藏：实现与验收

日期 2026-10-01。基线 `main` = `8ba3ca2`。本文件记录两项已推送修复的实现事实、
判别依据与真机验收，供日后追溯。两项修复相互独立，各自有回归测试。

- `8ba3ca2` 列宽跨原生全屏往返保留（新工单，无对应 wayfinding 票）
- `312bf52` 概览期间隐藏 Bar（工单 05 的修复提交；票面在同提交内更新）

## 一、全屏往返后列宽被重置

### 症状（用户报告）

用 `alt+=`（`spool.action.window.grow_width`）调宽 Chrome 所在列后，进入原生全屏
再退出，**列宽回到某个稳定值**，不是用户设的那个。

### 成因：既有行为，非回归

`fullscreen_exit_uses_ordinary_admission_and_forgets_custom_placement`
（`src/tests/interaction.rs:3749`）原本钉住的就是这个行为，其文档原文写着
"The previous custom width and stack placement are deliberately forgotten,
not restored."。链路：

1. 窗口转原生全屏时离开源 strip，`strip.remove(window)`
   （`src/ecs/workspace.rs:209`）**连列状态一起删除**，该列在源 Space 里不再存在。
2. 退出时走普通再接纳，`insert_at` 插入 `ColumnState::default()`
   （`src/ecs/layout.rs:838`），其 `width` 为 `InheritConfig`。

于是最终宽度由 `project_column_width`（`src/ecs/layout_intent.rs:150-154`）解析：

```
intent = if state.width == InheritConfig { configured_width.unwrap_or(inherited) } else { state.width }
```

`state.width` 是 `InheritConfig` 时取 `configured_width`，即配置里的窗口宽度规则。
用户 `~/.config/spool/init.lua:59-63` 有 `chrome = { bundle_id = "com.google.Chrome",
width = 0.66 }`，所以**修复前重置到的是 0.66**——一个稳定值而非任意默认，
这正是用户观察到的现象。

### 修法：宽度随窗口走

宽度是**用户对那一列的意图**，不是全屏这个动作的属性，所以让它挂在窗口上：

- `FullscreenReturnWidth(pub WidthIntent)`（`src/ecs.rs:508`），新组件。
- **捕获**（`src/ecs/workspace.rs:193-210`）：`strip.remove` 之前读 `state.width`，
  **`InheritConfig` 不捕获**，其余写入组件。
- **写回**（`src/ecs/triggers.rs:2065-2070`）：`insert_at`/`append` 之后紧接
  `strip.set_width_intent(id, width.0)`。必须在其后，因为 `insert_at` 刚插了
  一个全新 `ColumnState`，之前的写入会被丢弃。
- **清理**（`src/ecs/triggers.rs:1941`）：加入 `finish_pending_window_defaults`
  的 `try_remove` 列表，只存活一次接纳事务。

**位置策略未动**：返回窗口落在哪仍由既有 placement 决定，可能落在不同 index。
这一点是刻意的——`NativeFullscreenMarker.index` 记的是位置，复用它会让「宽度保留」
暗示「位置也恢复」，而位置恢复是被既有测试禁止的。两个事实分开携带。

**`InheritConfig` 不捕获**保证 [declarative-state 票 18](../wayfinding/declarative-state/issues/18-column-initialization.md)
的初始逻辑宽度决策不被绕过：没设过宽度的列仍走 ②/③ 路径。

### 优先级（回答「退出后宽度由谁决定」）

| 进全屏前那一列 | 退出后宽度 |
|---|---|
| 有显式宽度（含 `alt+=` 产生的 `ViewportRatio`） | 原值回来，且**压过 config 规则** |
| `InheritConfig`（未设过） | 不捕获 → config 规则接管 |
| 连规则也没有 | 票 18 的初始逻辑宽度 |

「显式意图压过规则」与 `alt+=` 自身行为一致：两者都写 `state.width`；intent 一旦
不是 `InheritConfig`，projection 不读 `configured_width`。
`refresh_column_width_defaults`（`src/ecs/triggers.rs:2148`）只写 `configured_width`
（经 `set_column_rule` → `set_column_default`，`src/ecs/layout.rs:605`、`:630`），
即 fallback 位；其 `!state.width_initialized` 播种分支（`src/ecs/layout.rs:614-623`）
被本修复的 `set_width_intent`（置 `width_initialized = true`）正确旁路。

### 判别测试

`fullscreen_exit_keeps_the_custom_column_width`（`src/tests/interaction.rs:3867`）。
旧代码上红（`left: Absolute(400.0) right: Absolute(317.0)`），修复后绿。**两侧都判别**：
停掉捕获、或停掉写回，任一单独失效即再次变红。

### 真机验收

本机 Space 1，两列（Orca `91243` / Chrome `99841`），用户 Chrome 规则 0.66 在场。
AX 设 `AXFullScreen` 进出原生全屏。两种形态各测一次：

| 设入形态 | 进全屏时源 Space | 退出后 |
|---|---|---|
| `Absolute(777.0)` | col2 整列消失 | col2 = `Absolute(777.0)` |
| `ViewportRatio(0.75)`（= `alt+=` 形态） | col2 整列消失 | col2 = `ViewportRatio(0.75)` |

第二行为用户报告的确切场景：`window grow width` 产出 `ViewportRatio`，且 config
规则 0.66 在场，退出后仍是 0.75 而非 0.66，证明显式意图压过规则。

> 探测方式：`spool window grow width --window <id>` 等价于 `alt+=`
> （同一 `grow_width` 动作）。**不**用 `spool space layout width <n>`——那个把数值
> 解析成 `Absolute` 点数，与 `alt+=` 的 `ViewportRatio` 不同形态。

### 文档同步

`fullscreen_exit_uses_ordinary_admission_and_forgets_custom_placement` 的文档注释已
改为宽度保留（测试体未动，它钉的是位置与落点策略，仍然正确）。未改任何 ADR：
无 ADR 规定宽度必须遗忘。

## 二、概览期间隐藏 Bar

用户 2026-09-27 报告的「Bar 的 MC 图标连点两次会切 Space」。
诊断过程、假设证伪、被否决的认领方案、以及桌面 Space 损失的说明，**完整记录在工单
[`05-mission-control-second-click-switches-space`](../wayfinding/bar-surface-seam/issues/05-mission-control-second-click-switches-space.md)**
（`Status: resolved`），此处不复制。

要点：概览自己的 Space 缩略条占满菜单栏带并拿走点击；修法是概览在时对 Bar 面板
`orderOut(None)`，而不是去抢那次点击。关键实现点：

- `PanelRecord::overview_hidden` + `set_hidden`（`src/bar/appkit.rs:828`），
  `orderOut`/`orderFrontRegardless`；用 `orderOut` 而非淡出，因为透明面板照样吃点击。
- 每帧幂等重评估（`Bar::overview_is_active`，`src/bar/runtime.rs:767`），
  `ensure_panel`（`src/bar/appkit.rs:898-907`）不把隐藏面板重排回顶。
- 任一显示器看到概览即全部隐藏（概览是整桌面属性）。
- `pointer_is_on_chrome`（`src/bar/appkit.rs:888`）跳过隐藏面板。
- `bar_projection_dirty` 加入 `MissionControlActive::is_changed()`（`src/ecs.rs:134`、`:199`），
  隐藏/恢复在该边界立即生效，不等 1 秒心跳。
- 被否决的全局 tap 认领方案已从 `src/platform/input.rs` 移除，该文件回到原样。

判别测试（`src/bar/runtime.rs`）：
`an_overview_hides_the_bar_instead_of_leaving_a_dead_toolbar`（:2040）、
`the_bar_comes_back_when_the_overview_closes`（:2066）、
`an_overview_on_any_display_hides_every_bar`（:2086）。抽掉发布后三条全红。

## 全量验证

推送前在 HEAD 上重跑：

- `cargo fmt --all --check` 干净。
- `cargo test --workspace --locked`：1334 + 24 + 6 + 98 + 5，全绿，0 failed，2 ignored。
- `cargo clippy -p spool --all-targets -- -D warnings` 与
  `--no-default-features --locked -- -D warnings` 均干净。

> 注意：`cargo check` 会漏掉 `clippy -D warnings` 能抓的类型（本仓出现过
> `match_same_arms` 逃过 check）。按 AGENTS.md，两者都要跑。

## 桌面状态

真机验收后已还原至基线：Space 1 可见、拓扑 `[1, 118]`、col1 = Orca `Absolute(1030.0)`、
col2 = Chrome `InheritConfig`（即由用户 0.66 规则接管，与验收前一致）。
全屏探测期间 macOS 自建的临时 Space 已自行回收。

工单 05 记录的 Space 损失（原 id 3 → 重建为 118）**不可恢复**，属诊断点击造成的
macOS 行为，已在该票「关于桌面 Space 的说明」中注明。
