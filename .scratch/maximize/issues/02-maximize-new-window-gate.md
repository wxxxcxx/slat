# 02: Maximize 期间新窗口 park 与 sheet 放行

**需要构建：** 在 Maximize 期间，新出现的普通标准窗口立即被移出可见区；sheet、dialog 与保存/password 面板放行并保持可见，不抢走被放大窗口的焦点。

**阻塞于：** 01: Managed Window 的 Alt+Enter Maximize toggle

**状态：** ready-for-agent

**Requires:** macos-27, accessibility

**Evidence:** .scratch/maximize/new-window-gate-evidence.json

- [ ] Maximize 期间新出现的 standard window 进入 offscreen park，不替换当前被放大窗口。
- [ ] Maximize 期间出现的 sheet/dialog/system dialog 与打开/保存面板保持原 frame 并可交互。
- [ ] 新窗口出现在其他 Known Space 或非 Visible Space 时不错误 park 当前可见 Space 的窗口。
- [ ] 新窗口 park 失败不等待、不回读；下一轮 dirty reconcile 幂等重试。
- [ ] 退出 Maximize 后，仍存在的这类窗口按当前链/profile 重建或回到浮动布局，不保留 offscreen effect。
- [ ] EngineHost scripted AX facts 与 domain 分类测试覆盖标准窗口、dialog、sheet 和保存面板边界；不把顶层 AX subrole 字符串重新硬编码在 daemon 中。
- [ ] 真机 sheet/dialog/保存面板视觉与输入行为：待人工验收。
