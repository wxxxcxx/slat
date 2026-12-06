# 02: 红绿灯的悬停 glyph 与未激活高光，按系统实物对齐

**需要构建：** 替身窗口的红绿灯与系统实物一致：
1. **默认不显示圈内字符**；鼠标移到**任意一个**按钮上时，三个按钮的字符（`×` / `−` / `+`）**同时出现**。
2. **未激活（灰色）态不是纯色**：上下方向有系统那种反光高光（上亮下暗的径向/线性渐变）。
3. 其余（显隐、焦点彩色、几何、绿钮点击切全屏）沿用票 01。

**阻塞于：** 票 01（`01-traffic-lights-visibility-and-style.md`），同一批文件，必须等 01 合入后再开

**状态：** ready-for-agent

**依据：** owner 2026-12-06 追加描述（悬停三者同时出字符、灰色态有反光高光）；系统实物采样事实包 `/tmp/facts-158-traffic-lights.md`

## 可行性（已确认）

- `CAGradientLayer` 在本仓 `objc2-quartz-core 0.3.2` 里存在（`generated/CAGradientLayer.rs`），只需在 workspace 依赖里打开 `CAGradientLayer` feature —— **不需要新增 crate**。
- 字符可直接用 `CATextLayer`（`×` `−` `+`，已启用 `CATextLayer` feature）或 `CAShapeLayer` 画路径；两者都已在用。

## 验收标准

- [x] 三个按钮的字符：默认隐藏；指针进入**任一**按钮的命中区 → 三个字符同时显示；离开 → 全部隐藏（四态 × 三按钮矩阵测试：`hovering_any_button_reveals_all_three_glyphs`，domain 侧 `one_hovered_control_reveals_all_three_glyphs`）
- [x] 未激活态：底色为「中性灰 + 上亮下暗的渐变高光」，与采样事实包里的色值/方向一致（`inactive_sheen`，§3.3 的九个 RGBA 停靠点，alpha 20%→16%，上下各 0.5pt 亮边）
- [x] 激活态：按事实包 §2.4 改为实测三色垂直渐变（`close_sheen`/`minimize_sheen`/`fullscreen_sheen`，核心停靠点 `#F55044`/`#FCB200`/`#00BC00`）。原验收假设「激活态是纯色」，事实包证明系统激活态本身也带上下高光
- [x] 几何、显隐、绿钮行为与票 01 一致，不重复实现
- [x] 所有色值与渐变停靠点归 `spool-domain::presentation`（`StandInSheenStop` / `STANDIN_SHEEN_STOP_COUNT`），平台侧零魔法数
- [x] `cargo test -p spool-domain -p spool-platform -p spool-daemon`、`./scripts/check` 全绿
- [ ] 真机项登记为 `待人工验收`：悬停三者同时出字符、灰色态有高光、与系统并排观感一致

## 实测停靠点（来自 `/tmp/facts-158-traffic-lights.md`，直接用）

**激活态**（14pt 圆内，位置 0=顶、1=底）：

| 位置 | 关闭 | 最小化 | 全屏 |
| --- | --- | --- | --- |
| 0.00 | `#FEC4B8` | `#F7F56B` | `#AFF88E` |
| 0.035 | `#FF9B91` | `#FFDB45` | `#7EF063` |
| 0.07 | `#F8665C` | `#FAB500` | `#4BC425` |
| 0.29 | `#F55044` | `#FCB200` | `#00BC00` |
| 0.50 | `#F16560` | `#FCC700` | `#43C11E` |
| 0.75 | `#F06861` | `#FECF30` | `#53C43A` |
| 0.93 | `#EF655F` | `#FECE29` | `#4EC235` |
| 0.965 | `#FF9791` | `#FFF256` | `#78EB66` |
| 1.00 | `#FEC2B9` | `#F6F67D` | `#A6F78B` |

**未激活态**（近白，alpha 渐变，顶部与底部各 1 个 2x 像素 ≈ 0.5pt 是 ~95% 亮的亮边）：

| 距圆顶(pt) | alpha | 非预乘 RGB |
| --- | --- | --- |
| 0.0 | 95% | (187,187,187) |
| 0.5 | 53% | (202,202,202) |
| 1.0 | 20% | (245,245,245) |
| 4.0 | 20% | (235,235,235) |
| 8.0 | 17% | (238,238,238) |
| 10.5 | 16% | (236,236,236) |
| 13.0 | 51% | (190,190,190) |
| 13.5 | 96% | (179,179,179) |

**结构**：上下亮边只在垂直方向出现（水平扫描两侧无亮圈、无暗描边、无外阴影）。实现上一条 `CAGradientLayer`（垂直方向、上述停靠点）即可，不必叠多层。

**未核实**：hover 时的字符字形/笔画/颜色（不移动指针拿不到 hover 光栅；调研 worker 试过 swizzle `_mouseInGroup:` 与 tracking area 均失败）。实现时按「系统惯例 + 视觉近似」取值，并在票面注明未核实。

## 实现记录

- 分支 `wxxxcxx/impl-158-t2-sheen`；runtime 提交见 `git log -1`（本票面同提交更新）。
- 平台绘制：`crates/spool-platform/src/standin_controls/layers.rs` 的按钮由 `CALayer` + `setBackgroundColor` 改为 `CAGradientLayer`（竖向 `startPoint(0.5,1.0)` → `endPoint(0.5,0.0)`，`masksToBounds` 裁成圆），每次 present 按 `button_sheen` 写入 9 个停靠点；`band.rs` 的符号栅格改为 `tinted_glyph_image`：取符号 alpha 覆盖、写成预乘 tint 像素，按 `glyph_color` 着色。
- 字符显隐：`StandInControlsPresentation::glyphs_visible()`（`hovered.is_some()`）一次判定驱动三个按钮，`layers::present` 只调用它一次；`hovered` 仍是命中区（含 `button_hit_padding = 4pt`）。
- 字号/尺寸：`spec.glyph_side = 6.0`（居中摆放，SF Symbol 保持宽高比拉伸）。
- **未核实（照票面要求标注）**：字符字形/笔画/颜色均为近似。事实包 §4.2 拿不到 hover 光栅；本实现用 SF Symbol 模板语义 + 按按钮色深色变体着色（红 `#6E241E`、黄 `#7A5500`、绿 `#005400`、未激活中灰 `#4A4A4A`）。真机验收时以「与系统并排观感一致」为准。
- 渐变常量：`inactive_sheen`（§3.3 九档 RGBA）、`close_sheen`/`minimize_sheen`/`fullscreen_sheen`（§2.4 九档），`sheen_rim_width = 0.5` 记录上下亮边实测厚度。
