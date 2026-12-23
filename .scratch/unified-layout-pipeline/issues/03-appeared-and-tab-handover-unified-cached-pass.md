# 03: 新窗口出现与原生 Tab 接管收敛至统一入口 Cached 模式

Status: ready-for-human
Blocked by: 01
Requires: macos-27, gui-session, accessibility, screen-recording, skylight

**需要构建：** 删除新窗口出现快速路径（`place_appeared_window`）与原生 Tab 切换接管（`try_rebind_appeared_tab_surface`）中绕开布局管线的裸写 `Instant` 逻辑。新窗口通过单窗实时事实纳入平铺树后，直接调用唯一布局入口的 `Cached` 模式立刻驱动整个可见 Space 重排（新窗口与被挤开的旧窗口同步走替身动画，不等全量 `AXWindows` 快照），待后续全量快照就绪后由同一入口的 `Live` 模式完成最终校准。

## 期望行为

- **新窗口出现（`WindowAppeared`）**：
  - 保留单窗事实读取与规则/分类判定（避免等待全量 `AXWindows` 快照的 ~1s 延迟）；
  - 新窗口纳入树并记入已知事实后，**不再自己算 `planned_window_write` 裸写 `Instant`**，而是直接调用唯一布局入口（`FactSource::Cached`、`SpaceVisibility::Visible`）重排整个可见 Space：
    - 被挤开的旧平铺窗口立刻走替身动画滑向新槽位；
    - 新窗口若已有屏幕内可见起点，同步走替身动画滑入新槽位；若无可见起点则直接落位。
  - 若新应用开窗动画覆盖了落位帧，仍通过统一对账/确认机制校准（不保留绕开布局记忆与表现层的裸写分支）。
- **原生 Tab 切换接管（`try_rebind_appeared_tab_surface`）**：
  - 重新绑定逻辑窗口与新 surface 后，通过统一布局入口对齐几何，不再裸写 `Place { Instant }`。
- 拖拽中（Split Handle / Slot Drag 激活）或 Maximize 激活时，遵守统一入口的既有护栏，不破坏零写与最大化状态。

## 不做什么

- 不改变窗口分类器（Tiled / Floating / Ignored）与窗口规则（Rules）的匹配优先级。
- 不阻塞等待全量 `AXWindows` 快照才响应新窗口出现。
- 不在本票运行真机测试；真机项标记 `待人工验收`。

## 验收标准

- [x] `place_appeared_window` 与 `try_rebind_appeared_tab_surface` 中的裸 `writer.write` 与手写 `standins.present` 已移除，全部改走唯一布局入口的 `Cached` 模式。
- [x] 确定性测试覆盖：
  - 新窗口出现且有可见初始 frame 时，新窗口与被挤开的旧窗口在同一次 `Cached` 布局中同步触发替身动画，无需等待全量快照；
  - 新窗口无可见起点时，旧窗口动画滑开、新窗口直接落位；
  - 规则判定为 Floating/Ignored 的新窗口不触发平铺重排；
  - 原生 Tab 切换接管后新 surface 通过统一入口对齐槽位；
  - 后续全量快照就绪走 `Live` 对账时，不产生重复动画或抖动。
- [x] `cargo test -p spool-domain` 与 `cargo test -p spool-daemon` 全绿，`cargo fmt --all --check` 通过。
- [ ] 真机验证：打开新应用窗口及切换原生 Tab 时响应迅速，旧窗口平滑滑开、新窗口平滑归位，无闪烁或被应用开窗动画打回（`待人工验收`）。
