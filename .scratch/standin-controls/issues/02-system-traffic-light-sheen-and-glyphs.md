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

- [ ] 三个按钮的字符：默认隐藏；指针进入**任一**按钮的命中区 → 三个字符同时显示；离开 → 全部隐藏（四态 × 三按钮矩阵测试）
- [ ] 未激活态：底色为「中性灰 + 上亮下暗的渐变高光」，与采样事实包里的色值/方向一致（渐变层或径向高光，由事实包决定）
- [ ] 激活态（焦点）仍为三色纯色圆（系统激活态本身没有明显高光，按事实包确认）
- [ ] 几何、显隐、绿钮行为与票 01 一致，不重复实现
- [ ] 所有色值与渐变停靠点归 `spool-domain::presentation`（不留平台侧魔法数）
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon`、`./scripts/check` 全绿
- [ ] 真机项登记为 `待人工验收`：悬停三者同时出字符、灰色态有高光、与系统并排观感一致
