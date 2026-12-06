# 01: Toast 视觉收敛到一个方法，默认阴影 + 可配描边 + 滑入/滑出动画

**需要构建：** Toast 不再是一行裸文字，而是一个**带底色的圆角块**（文字在中间）：默认带**阴影**；**描边可配置**（宽度 0 = 不画）。出现时从**屏幕上方滑入**（伴随淡入），停留后**向上滑出并淡出**消失。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** owner 2026-12-06（原话：给 toast 优化一下样式；把它提取成一个方法吧；显示的时候可以通过一个动画来显示；默认样式应该要有阴影；还可以设置描边；默认出现动画由顶部滑出来，消失动画从中间再滑上去消失）；ADR-0038 Toast Amendment（Overlay 瞬态过渡层、永不进 input shape）

## 现状（供对照）

- `crates/spool-platform/src/overlay/toast.rs`：`CATextLayer` 纯文字，`setForegroundColor` + 居中 + 换行；生命周期只有**透明度**关键帧（`fade_animation`，停留 + 淡出），无位移、无底色、无阴影、无描边；`layer.setOpacity(0.0)` 作为模型终值。
- 呈现常量在 `crates/spool-domain/src/presentation/toast.rs`（`TOAST_FADE_DURATION_MS = 300`、`TOAST_TOP_INSET = 64`、字号比例、行高比、宽度比）。
- 配置 `toast = { enabled, durationMs, position }`（`default.toml:37-42`）。

## 设计（已定，按此实现）

1. **一个构造方法**：把「一块 Toast 长什么样」收敛成单一入口（例如 `ToastLayer::new(frame, font_size, text, &spec) -> Retained<CALayer>`，或 `styled_toast_layer(...)`），内部按顺序搭建：容器 `CALayer`（圆角、底色、阴影、可选描边）→ 文本 `CATextLayer`。**平台不留任何样式数字**，全部来自 `ToastPresentationSpec`。
2. **样式常量进 domain**：圆角半径、容器内边距、底色（含 alpha）、文字色、阴影（`enabled` / `opacity` / `radius` / `offset_y`）、描边（`color` / `width`，`width = 0` 即关）。默认：阴影开（轻，radius 约 12pt、offset 约 2pt、opacity 约 0.35）、描边关。
3. **配置扩展**（保持向后兼容）：`toast` 段新增 `shadow = <bool>`（默认 `true`）与 `stroke = { color, width }`（默认 `width = 0`）；`position` 仍只接受 `top`。
4. **动画**：
   - 出现：位移 `y` 从 −Δ（上方）到 0，`opacity` 0 → 1，时长约 180ms、ease-out；Δ 取容器高度的 0.6 倍（常量）。
   - 停留：不变（`durationMs`）。
   - 消失：`y` 0 → −Δ2 向上滑出 + `opacity` 1 → 0，时长沿用 `TOAST_FADE_DURATION_MS`（300ms）。
   - 三段合成一条 `CAAnimationGroup`（或等价关键帧），**以模型值为终态**（层最终不可见、由 delegate 自删），不要出现首帧跳变（参考焦点环那次 `fillMode` 教训）。
5. **不改**：`active_toast_count` 口径、永不进 `input_shape`、latest-wins 替换、每类文案、配置 `enabled=false` 全静音。

## 验收标准

- [ ] 视觉构造只有一个入口方法；平台文件里不出现样式魔法数（行宽/圆角/阴影/描边全部来自 spec）
- [ ] spec 常量：圆角、内边距、底色、文字色、阴影三件套、描边两件套，各有默认值与文档注释
- [ ] 配置：`shadow`（bool，默认 true）、`stroke = { color, width }`（默认 0）；旧配置（无这两项）行为不变；类型/值错误仍报错
- [ ] 动画：出现从上方滑入 + 淡入；消失向上滑出 + 淡出；两者时长与 Δ 都是常量；首帧不跳变（模型值 = 终态）
- [ ] 测试：纯函数级——动画的 from/to 值、时长、`shadow=false` 与 `stroke.width=0` 时的图层属性断言；呈现层结构断言（不得出现裸 `setFrame`/`setBounds`，几何仍走 `place_layer`）
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon -p spool-config`、`./scripts/check` 全绿
- [ ] 真机项登记为 `待人工验收`：带阴影的圆角块观感、顶部滑入/向上滑出是否自然、描边开启后是否清晰、不遮挡不拦截点击
