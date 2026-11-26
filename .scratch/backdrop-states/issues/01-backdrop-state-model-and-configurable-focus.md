# 01 — 底板状态模型与可配置的焦点底板

Status: resolved
Blocked by: none
Requires: macos-27, accessibility, visual-observation

Type: task

## 目标

把「焦点气泡底板」升级为通用的**底板状态**管线，并让用户能用

```lua
backdrop = {
  enabled = true,
  focus = { background = "none", border = "white" },
}
```

改焦点底板的底色与边框色，或把两者都设成 `"none"` 关掉它。**默认配置下外观与今天逐像素相同。**

本票只接入 `focus` 一个状态；`dragSource` / `dragTarget` / `dragTargetActive` /
`splitResize` / `maximized` 的配置键分别由 02–04 票加入，避免出现「配了但没生效」的字段。

## 背景

- 底板几何：`crates/spool-domain/src/focus.rs:129-160`（`bubble_rect` = 叶容器矩形，
  圆角 = `windowCornerRadius + containerPadding`）。
- 呈现端口一次只能给一个 placement：`crates/spool-domain/src/focus.rs:184-187`。
- AppKit 每个 Space 一个窗口：`crates/spool-platform/src/focus_backdrop.rs:16-184`。
- 视觉常量硬编码在 `crates/spool-domain/src/presentation.rs:75-102`，颜色只有
  `White` / `Label` / `Accent` 三个语义枚举（`:21-26`）。
- 配置解析入口：`crates/spool-config/src/parse.rs:10-44`；内置默认
  `crates/spool-config/resources/default.lua`。

## 修复

1. **领域类型**（`crates/spool-domain`）
   - `BackdropState { Focus, DragSource, DragTarget, DragTargetActive, SplitResize, Maximized }`
   - `BackdropSurfaceKey { Window(WindowId), SplitResize }`
   - `BackdropSurface { key, state, rect, corner_radius }`
   - `BackdropPresenting { present(space, &[BackdropSurface]); retain_spaces(&BTreeSet<SpaceId>) }`
   - 纯函数优先级解析：输入「每个窗口的候选状态集合」+ splitResize 是否存在，
     输出 `Vec<BackdropSurface>`。本票只有一个候选状态 `Focus`，但函数要按完整优先级
     （`dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus`）
     实现并单测，后续票只填候选，不再改判定。
   - `needs_placement` 复用（`focus.rs:162-164`）。
2. **颜色值**（`crates/spool-domain::presentation`）
   - `BackdropColor { None, Semantic(PresentationColor), Rgba(u8, u8, u8, u8) }`，
     解析 `"none"` / `"white"` / `"label"` / `"accent"` / `#RRGGBB` / `#RRGGBBAA`。
     非法串返回带字段名的错误。
   - `BackdropStyle { material: Option<PresentationMaterial>, background: BackdropColor,
     border: BackdropColor, border_width: f64, window_level, collection_behavior }`，
     focus 的默认样式复刻 `FocusBackdropPresentationSpec::default()`
     （HudWindow、BelowNormal(1)、白色 1pt、transient + ignoresCycle）。
   - `FocusBackdropPresentationSpec` 与 `FocusBackdropPlacement` 迁移到新类型后删除
     （不留两套 spec）。
3. **配置**（`crates/spool-config`）
   - 顶层 `backdrop` 表：`enabled`（boolean，默认 true）、`focus` 表
     （`background` / `border`，默认 `"none"` / `"white"`）。
   - 未知子键报错（与 `keys` 条目一致）；`backdrop` 是其它类型时报
     `expected table`。字段写错不能静默回退整份配置之外的任何东西——沿用现有
     「整份配置回退 + stderr 带行号」策略。
   - `LayoutConfig` 增加 `backdrop: BackdropConfig`；`Default` 必须产出今天的观感。
   - `crates/spool-config/resources/default.lua` 增加注释良好的 `backdrop.focus` 段。
4. **平台**（`crates/spool-platform`）
   - `focus_backdrop.rs` 改造成通用 `BackdropWindows`：
     `BTreeMap<(SpaceId, BackdropSurfaceKey), BackdropWindow>`；同 key 只在
     rect / state / style 变化时移动；缺席的 key 只 `orderOut`，不销毁；
     `retain_spaces` 按 Known Space 集合退休（对齐 ADR-0028 的 `retain_split_handle_spaces`，
     `crates/spool-platform/src/system_interaction.rs:393-410`）。
   - 窗口结构：`NSVisualEffectView`（有材质时）+ 可选底色图层 + 边框图层；
     `ignoresMouseEvents(true)`、无阴影、透明背景。
   - `NSColor` 映射新增 sRGB 分支（`crates/spool-platform/src/presentation.rs:30-36`）。
5. **daemon**（`crates/spool-daemon`）
   - `present_focus_backdrop()` → `present_backdrop()`；三个 early return 保持
     （`engine_host.rs:3067-3081`），覆盖规则保持（`:3100-3131`）。
   - 所有既有调用点不改语义：`engine_host.rs:475,478,498,642,821,2003,2032,2880,2888,2900,2919,2931,2935,2941,2953,2962,2979`、
     `interaction.rs:194,478`、`reconcile.rs:153,165,176,180,211`。
   - shutdown 清空底板面（`engine_host/shutdown.rs:46`）。

## 测试范围

```shell
cargo test -p spool-domain
cargo test -p spool-config
cargo test -p spool-platform
cargo test -p spool-daemon
```

覆盖：

- 优先级纯函数：焦点被更高优先级覆盖、两个颜色都是 `"none"` 时下沉、空候选集输出空。
- 几何不变：默认配置下 `focus` 面的矩形 = `compute_container_layout` 的叶容器矩形，
  圆角 = `windowCornerRadius + containerPadding`。
- 配置：缺省 / 只给 `background` / 只给 `border` / `#RRGGBB` / `#RRGGBBAA` /
  `"none"` / 语义名 / 非法串 / `enabled = false`。
- 平台：同一 Space 的同一 key 复用同一个窗口实例；rect 变化只移动；
  Space 切换不对其它 Space 的窗口 `orderOut`；`retain_spaces` 只销毁集合外的窗口。
- daemon：暂停平铺、无显示器、无当前树时底板面为空；覆盖时跳过 focus 面；
  底板呈现不产生窗口写入、不产生 Dirty Mark、不触发 reconcile。

## 真机验收

1. 默认配置启动后，焦点底板的矩形、留白、颜色、边框粗细与升级前一致。 `待人工验收`
2. `backdrop.focus.border = "#FF3B30"` 后重启 daemon，焦点边框变红且位置不变。 `待人工验收`
3. `backdrop.focus = { background = "none", border = "none" }` 后重启 daemon，焦点底板消失，
   其它 Overlay（把手、替身）不受影响。 `待人工验收`
4. 切换 Space 再切回，底板立即出现，没有空白帧或重建闪烁。 `待人工验收`

## 边界

- 不改布局几何、Window Chain、Slot Profile、Slot Drag 语义。
- 不改 collection behavior 与窗口层级（focus 仍是 `BelowNormal(1)`）。
- 不写真实窗口、不读 live frame、不产生 Dirty Mark。
- 暂不接入其它四个状态，也不改 Slot Drag 反馈窗口。

## Answer

已实现（w-implement；seam 为 `crates/spool-domain/src/backdrop.rs::backdrop_surfaces`
与 `spool-config` 的 `backdrop` 解析）。

- 新增 `spool-domain::backdrop`：`BackdropState` / `BackdropSurfaceKey` /
  `BackdropSurface` / `BackdropCandidates` / `BackdropPresenting`，优先级纯函数一次写全
  （`dragTargetActive > dragTarget > dragSource > splitResize > maximized > focus`），
  后续票只填候选，不再改判定。`FocusBackdropPlacement` / `FocusBackdropPresenting` 删除。
- `BackdropPresentationSpec` 取代 `FocusBackdropPresentationSpec`：六状态样式、
  语义色 / 十六进制色、材质与层级显式入 spec；focus 默认仍是 HudWindow +
  `BelowNormal(1)` + 白色 1pt + 无底色。
- `LayoutConfig` 增加 `BackdropConfig { enabled, focus }`；解析接受
  `"none"` / `"white"` / `"label"` / `"accent"` / `#RRGGBB` / `#RRGGBBAA`，
  未知子键与非字符串值拒绝整份配置。`default.lua` 增加 `backdrop` 段。
- `spool-platform` 的 `focus_backdrop.rs` 换成 `backdrop.rs::SystemBackdrop`：
  `BTreeMap<(SpaceId, key), window>`、稳定 key 复用、按 Space 隐藏、
  `retain_spaces` 按 Known Space 集合退休（已接在 `retain_split_handle_spaces` 旁）。
- daemon 的 `present_focus_backdrop` 全部改为 `present_backdrop`；无显示器 / 无当前树 /
  暂停时 `present(None, &[])`，覆盖规则按面判定且不作用于 `maximized`。

评审（w-code-review，规范轴 + 规格轴）发现并已修复：`cargo fmt` 未跑（已格式化）；
平台层重新硬编码 HudWindow/BehindWindow/Active（改为 spec 字段）；
`retain_spaces` 没有生产调用点（已接线）；无显示器/无当前树时错误地只隐藏当前 Space
（恢复为全局隐藏，与 spec §5 一致）；删除的焦点放置测试未记入
`.scratch/rust-core-rewrite/test-ledger.toml`（已补替代 evidence）。规格轴另指出
拖动状态层级与「复现今天」冲突：按设计保留 `BelowNormal(1)`，并在 ADR-0029 与 spec §5
写明这一有意变化。

验证：

```shell
cargo test -p spool-domain    # 198 passed
cargo test -p spool-config    # 31 passed
cargo test -p spool-platform  # 73 + 16 passed
cargo test -p spool-daemon    # 275 passed
cargo check -p spool-platform --bins
cargo clippy -p spool-domain -p spool-config -p spool-platform -p spool-daemon --all-targets
```

真机项保持 `待人工验收`；未运行 `test-system` / real-machine probe。
