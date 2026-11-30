# 03: 六点 grip 样式与三态交互反馈

Status: ready-for-agent
Blocked by: 02 — Slot Drag Handle 迁回 Overlay
Requires: macos-27, visual-observation

Type: task

**需要构建：** 用户看到的 Slot Drag Handle 从 24×18 药丸变成六点 grip（2×3 白色半透明点阵）；指针进入可见区域时变亮变显眼，按下时变成强调色实色反馈，松手/拖动进入既有手势路径。常驻观感是「隐约可见的白色点阵」（hover 前为 rest 态），不再是有底色的 pill。

## 要做的

1. **presentation 常量（`spool-domain`，唯一来源）**
   - 按 ADR-0043 §3 表扩展 `SlotDragHandlePresentationSpec`：`dot_count` (2,3)、`dot_diameter` 3.0、`dot_spacing` 4.0、`grip_padding` 4.0、`hit_size` 20×20、`rest_color` 白 α0.55、`hover_color` 白 α0.90、`pressed_color` Accent α1.0、`corner_radius` 4.0、`enter_delay` 80ms、`exit_delay` 150ms；删除旧药丸常量 `width` / `height` / `fill_color` / `fill_alpha`（`top_inset` 保留）。
   - 01 票若已引入延迟常量，此处统一收编为正式值；hit rect 从 `hit_size` 推导（01 的差集与 02 的 shape 消费同一来源，不出现第二套尺寸真值）。
2. **grip 绘制（`spool-platform`，只映射 AppKit/CALayer 原语）**
   - dot grid：`dot_count` 个圆点 CALayer（或单层多 path），按 `dot_spacing` 网格排布、`grip_padding` 内缩于 hit rect；颜色/透明度完全取自 spec，禁止硬编码。
   - 三态是颜色插值目标，不新增状态机：rest ↔ hover ↔ pressed 由 01 的状态机与 mouse down/up 驱动；按下反馈即时（mouse down 当帧生效），拖动中保持 pressed。
   - hit rect（20×20）不绘制，只用于差集/hover/shape；点阵（约 14×14）居中。
3. **测试**
   - presentation：常量表驱动断言（默认值、config 覆盖路径若存在则同步）。
   - platform：layer 数/几何/颜色随态变化的确定性断言（grip 点数 = `dot_count`、间距、三态颜色映射）；ledger 记录被替代的旧 pill 断言。
   - daemon：三态驱动事件（enter/leave/down/up）→ 平台调用序列的 fake presenter 断言。

## 验收

- [ ] `SlotDragHandlePresentationSpec` 只含 grip 常量组 + `top_inset`；旧药丸常量及其引用全部清除，无第二套尺寸/颜色真值。
- [ ] platform 的 grip 绘制完全由 spec 驱动；三态颜色映射有确定性断言；按下反馈在 mouse down 当帧生效。
- [ ] 三态切换不引入新状态机（复用 01 状态机 + mouse down/up）；fake presenter 断言事件序列。
- [ ] 被替代测试按 ledger 规则同一提交记录替代 evidence。
- [ ] `cargo test -p spool-domain`、`cargo test -p spool-platform`、`cargo test -p spool-daemon`、`./scripts/check` 通过。
- [ ] 待人工验收：rest 态白色半透明点阵在深/浅桌面都可辨认（不可辨则调 `rest_color`，改常量即改观感）；hover 增强与按下反馈肉眼可辨；光标方向正确。

## Comments
