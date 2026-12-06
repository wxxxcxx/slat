# 00: ADR 与 GLOSSARY 校准（焦点环、Monocle、焦点真值化、Focus Backdrop 退役）

**需要构建：** 维护者与后续 agent 读 ADR 与术语表时，能读到本次三项决定的正式条文：Focus Backdrop 退役（Underlay 保留其余四态）、焦点发光环是 Overlay 的瞬态过渡层（`active_focus_ring_count` 口径、静止态新定义）、Maximize 升级为 Space 级显示模式 Monocle（目标规则、直接交接、退出路径）；术语表里不再有「Focus Backdrop / focus 兜底」这类与实现相反的表述，并新增 Focus Ring、Monocle、Unknown Config Key 三个词条。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

**依据：** `.scratch/focus-truth-monocle/spec.md`

- [ ] `docs/adr/0029-backdrop-is-a-state-indicator.md` 追加 Amendment：`Focus` 状态退役，Underlay 保留 `dragSource`/`dragTarget`/`dragTargetActive`/`splitResize`/`maximized`；优先级表变为 `dragTargetActive > dragTarget > dragSource > splitResize > maximized`；「两个颜色都关掉时下沉」规则不变；焦点视觉改由 Overlay 焦点环承担（指向 ADR-0038 Amendment）
- [ ] `docs/adr/0038-screen-object-layers.md` 追加 Amendment：Underlay 与 Backdrop 不退役（只有 Focus 状态退役）；焦点环是 Interaction Overlay 的**瞬态过渡层**（每次焦点变化独立图层、动画完自删、永不进 `input_shape`、不是新的事件源）；`OverlayPanelFacts` 新增 `active_focus_ring_count` 且 `visible_layer_count` 不计入在途环；「静止态」= 无手势且所有环淡出完毕，此时仍为零可见图层、零输入形状
- [ ] `docs/adr/0023-maximize-is-transient-per-space-state.md` 追加 Amendment：Maximize 升级为 Space 级显示模式 **Monocle**（按 Space、会话内有效、不持久化）；目标规则四支（本 Space 平铺窗口 / 浮窗或非受管标准窗口 / 非标准窗口 / 别的 Space）；目标交接只写 A 与 B、其余窗口保持停放；退出路径（目标关闭、daemon 重启、拓扑变化、tiling 关闭）；快捷入口沿用现有 Maximize 动作名
- [ ] `GLOSSARY.md`：删除「Focus Backdrop」词条；改写「Backdrop」「Backdrop State」为四态并去掉 `focus` 兜底；改写「Maximize」为 Monocle 语义（保留「Maximize Return Frame」）；新增「Monocle」「Focus Ring（焦点发光环）」「Focus Changed（焦点变化事件）」；在「Focus Owner」里写明焦点只有两个来源（事件轨迹 / 实时查询），不再持久化，读失败 fail-closed；新增「Unknown Config Key（未知配置键）」说明未知键只警告、值与类型错误仍报错
- [ ] 未修改任何 `.rs` 文件、配置样例、`scripts/` 与 `.scratch/focus-truth-monocle/spec.md`；`./scripts/check` 绿（文档契约与 ticket 校验）
