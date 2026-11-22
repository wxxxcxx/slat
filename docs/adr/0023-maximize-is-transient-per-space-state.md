# Maximize 是 Known Space 的瞬时布局模式

> Status: Accepted. 2026-11-23.

`maximize` 不是原生 macOS 全屏，也不是第二份 Window Chain。它是一个 Known Space 上的瞬时布局模式：记录正在放大的 WindowID、该窗口原本的层级与 frame；其余仍留在 Window Chain/Floating Layer 中的窗口只是在这一模式下获得 offscreen park effect。Window Chain、Slot Profile、Focus Owner、Floating Layer 顺序与 `user_floating` 继续是唯一持久布局真值，退出时按当前链与 profile 重建原布局。

这样选择是因为 maximize 必须同时覆盖平铺与浮动窗口、必须在焦点切换后仍能可靠还原，并且不能让“放大时的窗口列表”成为链之外的第二种真值。把被放大窗口从链中移除会丢失槽位与 profile 的对应关系；把其余窗口移出链会改变插入/关闭语义。临时 park 与现有代理态共享同一 Layout Memory parked 投影，因此退出、rescue 与 daemon restore 都不需要新增第二套停放记录。

退出路径固定为再次按 Alt+Enter、被放大窗口关闭、daemon 重启与显示器拓扑变化。显示器变化取消模式后，下一次布局使用新 `visibleFrame`；不尝试把旧的最大化 frame 跨拓扑续命。新出现的标准窗口若非 sheet/dialog/保存面板，立即进入 offscreen park；这些拒绝写入的窗口由后续 dirty reconcile 幂等重试，不等待、不回读。

## 考虑过的方案

- **把被放大窗口移出 Window Chain，单独保存 frame**：否决。会丢失焦点、槽位、比例与关闭后的回退语义，并需要链之外的第二种窗口列表。
- **把其余窗口从 Managed Window 中移除**：否决。它们会失去对账、关闭跟踪与 Space 归属；临时停放在链内更接近现有代理窗口模型。
- **用原生 fullscreen / `AXFullScreen`**：否决。用户要求保留菜单栏与 Dock，语义是铺满当前显示器 `visibleFrame`。
- **为最大化新建第二个 layout tree**：否决。Window Chain 与 Slot Profile 已是唯一平铺真值；第二次重建的树只增加同步面。
