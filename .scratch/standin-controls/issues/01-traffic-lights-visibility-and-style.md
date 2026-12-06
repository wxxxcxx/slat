# 01: 红绿灯只在悬停/聚焦时显示，非焦点全灰，样式对齐系统

**需要构建：** 替身窗口左上角的三个按钮与它们所在的那片标题带，**常规状态完全不显示**；鼠标移入该替身、或该窗口获得焦点时显示。按钮只有在该替身正是焦点窗口时才是彩色（红/黄/绿），否则三个全灰。绿色按钮：**点击切换全屏**，不再在鼠标移入时弹出「进入全屏」菜单。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** ADR-0031（替身控件住在替身窗口内）、ADR-0025（替身显示快照 + 图标徽标）、Item #158

## 已知实现位置

- 控件绘制：`crates/spool-platform/src/standin_controls/`（`mod.rs`、`band.rs`（311 行，含 band 几何/遮罩/veil/`blurred_band_image`）、`layers.rs`（按钮图层、`button_frames`、显隐）、`tests.rs`）。
- 控件类型与命中：`StandInControl`（见 `standin_controls/layers.rs` 与 `system_standin/types.rs` 的 `button_frames`）。
- 悬停菜单：`crates/spool-platform/src/standin_menu.rs`（绿色按钮的「进入全屏」菜单入口）。
- 配置：`standinControls = { enabled, blur }`（`crates/spool-domain/src/config.rs:181-193`，`crates/spool-config/resources/default.toml:30`）。
- 焦点事实：替身是否有焦点由引擎侧决定并下发（`StandInControlLayers` 的 state 数组；找 `StandInControlState`）。

## 设计（已定，实现照此走）

1. **可见性三态**：`Hover`（指针在该替身窗口内）或 `Focused`（该替身代表焦点窗口）→ 显示；其余 → 隐藏（按钮与标题带一起隐藏，不是只隐藏按钮）。
2. **配色**：`Focused` → 彩色三色（红 `#FF5F57`、黄 `#FEBC2E`、绿 `#28C840`）；`Hover` 但非焦点 → 三个**灰**点（系统语义：非活动窗口的按钮是灰的）。灰值取系统非活动态的中性灰（约 `#8A8A8E`，实现在呈现层常量）。
3. **几何与配色对齐系统（实测值见 `/tmp/facts-158-traffic-lights.md`）**：圆直径 **14pt**、圆心间距 **23pt**（间隙 9pt）、首圆左缘 inset **9pt**（普通窗）或 **19pt**（unified toolbar 窗）、垂直居中于标题栏那一行（普通窗 32pt 标题栏中心距顶 16pt）；半径 = 直径/2。激活态配色实测为 **`#F55044` / `#FCB200` / `#00BC00`**（macOS 27 比经典三色更暗更低饱和）；未激活态是**近白 alpha 20%→16% 的垂直渐变**（合成到深色标题栏约 `#505259`→`#474850`），上下各有约 0.5pt 近不透明亮边，无暗描边、无外阴影。**本票允许先做纯色/单灰阶近似**，但常量名与取值按实测值写，并在票面注明「亮边与垂直渐变在票 02 补」。
4. **绿色按钮**：删除悬停触发的「进入全屏」菜单路径；保持点击 → 切换原生全屏（与系统绿钮一致）。菜单代码若只服务于此，整段退役并在测试账本登记。
5. **与既有配置的关系**：`standinControls.enabled = false` 时按钮与标题带都不存在（现状不变）。

## 验收标准

- [ ] 显隐：非悬停非焦点 → 按钮与标题带都隐藏；悬停 → 显示且为灰色；焦点 → 显示且为彩色；离开悬停且失焦 → 回到隐藏（确定性测试覆盖四态矩阵）
- [ ] 几何：直径/间距/inset/垂直居中按上面的常量，新增常量归 `spool-domain::presentation`
- [ ] 配色矩阵：焦点三色、非焦点三点全灰，逐项断言
- [ ] 绿钮：无悬停菜单（断言菜单路径不再被调用/不存在）；点击仍切换全屏（既有测试或新增测试）
- [ ] 若 `standin_menu.rs` 因此变成零引用，按仓规删除并在 `.scratch/rust-core-rewrite/test-ledger.toml` 登记替代证据
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon`、`./scripts/check` 全绿；未改 `crates/spool-cli`、动画与焦点环
- [ ] 真机项登记为 `待人工验收`：悬停显形/离开隐藏、失焦变灰、焦点彩色、绿钮点击进全屏且无菜单、观感与系统一致
