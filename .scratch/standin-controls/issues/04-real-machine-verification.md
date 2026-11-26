# 04: 替身控件的真机视觉与行为验收

**需要构建：** 在 01–03 合入后，用真机覆盖 deterministic 测试证明不了的部分：遮罩带在真实 app 截图上的遮蔽效果、hover 观感、红黄绿在 parked 真实窗口上的关闭/最小化/全屏、全屏 Space 进出、保存 sheet 可见性，以及既有替身/Space/Maximize/焦点路径的回归。按结果校准 presentation tokens（尺寸、veil alpha、fade 时长），并把证据写入本 feature 的 evidence。

**阻塞于：** 01「替身控件带、悬停显形与红点关闭」、02「黄点最小化真实窗口」、03「绿点全屏与悬停菜单」

**Status:** ready-for-agent

**Requires:** macos-27, gui-session, accessibility, screen-recording, multi-space, visual-observation, chrome-or-electron, textedit

**Type:** task

## 验收

- [ ] `./scripts/feature-preflight --deep --json` 记录环境；缺少 `multi-space` / `screen-recording` / `visual-observation` / `chrome-or-electron` 时相关项保持 `BLOCKED`，不以 deterministic 测试冒充 PASS。
- [ ] 若新增 `RM-CONTROLS-*` case：在同一提交同时改 `scripts/real-machine-regression`（CASES、selected_cases、所需 profile）与 `docs/agents/real-machine-regression.md` 的对应 section；`./scripts/check-doc-contracts` 通过。若不新增 RM case，本票的真机项只登记在本文件并标 `待人工验收`，不用 runbook 冒充。
- [ ] **视觉矩阵**（人眼 + 截图，至少 Chrome、Telegram、Notes；截图存 `.scratch/standin-controls/` 或 evidence 指定路径）：
  - [ ] 替身默认只看到 band，截图里原有的红绿灯完全不可辨（不是「隐约可见」）。
  - [ ] band 从左上向内容区自然渐清，没有硬边、没有整块实色感；浅色与深色 app 截图都成立。
  - [ ] 指针进入替身：红黄绿在 ~0.12s 内淡入；离开：~0.18s 淡出；快速进出无闪烁。
  - [ ] 单个按钮 hover 出现 glyph；按下加深；禁用按钮置灰；不支持的按钮不出现且不留空位。
  - [ ] 绿钮悬停 320ms 菜单出现，位置正确、不超出屏幕；离开或点击外部关闭。
  - [ ] 极小替身（低于最小尺寸）只保留 band、无控件；band 不溢出 bounds。
  - [ ] 1x 与 2x、浅色与深色外观下按钮/band 观感一致。
- [ ] **关闭矩阵**：
  - [ ] Chrome / Telegram / Notes 替身点红点后真实窗口关闭，替身消失，无残留窗口。
  - [ ] TextEdit 未保存文档：点红点后保存 sheet 出现在替身位置（不是屏外），可选择保存/不保存/取消；取消后替身按 reconcile 恢复。
  - [ ] 关闭动作期间不出现真实窗口被重新 park 的抖动。
- [ ] **最小化矩阵**：
  - [ ] 三个 app 点黄点后窗口进入 Dock，替身消失；从 Dock 恢复后窗口回到布局；若仍装不下，替身重建且控件能力重新可用。
  - [ ] 恢复后不残留 pressed/hover/menu 状态。
- [ ] **全屏矩阵**：
  - [ ] 三个 app 点绿点进入原生全屏；动画从替身矩形开始（不是屏外角落）；全屏 Space 出现，替身随原 Space 隐藏。
  - [ ] 在全屏 Space 用 macOS 自己的绿钮退出；窗口回到原桌面 Space，布局/替身恢复。
  - [ ] 全屏期间 Spool backdrop、Split Handle、Slot Drag Handle 不出现异常；退出后交互正常。
  - [ ] 多 Space 下：替身只在所属 Space 可操作；切到别的 Space 后控件/菜单消失，不跨 Space 抢焦点。
- [ ] **回归**：
  - [ ] 切 Space 返回或替身重建后立即把指针移入：cluster 直接以正常彩色出现，不出现全灰禁用态；能力尚未读回时 cluster 延迟出现而不是先画灰（待人工验收；deterministic 覆盖在 `a_space_return_reuses_the_known_capabilities_instead_of_drawing_a_dead_cluster`、`a_rebuilt_standin_reuses_the_capabilities_already_read_for_its_window`、`a_cluster_with_no_capability_read_yet_is_never_drawn_dead`）。
  - [ ] 替身截图 500ms 刷新、Space 错位重建、Maximize 进出、焦点切换、Split/Slot Drag、Stage Manager 暂停/恢复均与改动前一致。
  - [ ] idle CPU / WindowServer 无明显上升；hover 不产生每帧布局或窗口写；截图刷新不重复创建窗口。
  - [ ] `standinControls.enabled = false` 与改动前逐像素一致；`blur = false` 保留控件但不画 band。
- [ ] 失败路径：关闭被 app 拒绝、全屏超时、能力读取失败、Accessibility 拒绝时，日志包含 `window` / `control` / `action` / `outcome` / `reason`，UI 回到可重试状态，不留下半隐藏菜单或卡住的 pressed。
- [ ] 记录真机结论与未覆盖项；任何未执行项保持未勾选并写 `待人工验收` / `BLOCKED`。只有实际 PASS 的项才勾选。

## Answer

（实现与真机执行后填写。）
