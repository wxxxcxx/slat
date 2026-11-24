# 02: 黄点最小化真实窗口

**需要构建：** 把 01 画出的黄点接上真实窗口的最小化：能力可用时启用；点击后直接 `AXMinimized = true`（既有 `WindowWriting::minimize`），失败再 `AXPress(AXMinimizeButton)`；进入宽限期，收到 `Minimized`/`Restored` 或超时后收敛。最小化不需要 reveal。

**阻塞于：** 01「替身控件带、悬停显形与红点关闭」

**Status:** ready-for-agent

**Requires:** none

**Type:** task

## 验收

- [ ] 黄点的能力映射接线：`AXMinimizeButton`（element + `AXPress` + `AXEnabled`）或 `AXMinimized` settable 任一成立即 available；disabled 时置灰不可点；都缺失时隐藏黄点，红/绿按剩余顺序左对齐（复用 01 的布局函数）。
- [ ] 点击派发 `StandInControlAction::Minimize`：直接调 `WindowWriting::minimize`（`AXMinimized=true`）；失败时尝试 `AXPress(AXMinimizeButton)`（需要把按钮元素读取/按下封装到 `spool-platform`）；若仍失败且原因指向 app 未激活，可 `activate_application`（不 reveal）后重试一次，仍失败记 Error。不 reveal、不 place 真实窗口。
- [ ] 动作前插入 Control Action Grace：宽限期内该窗口的布局写入被丢弃；`Minimized` 或 `Restored` 清除；超时 1.5s 清除并记 `Notice`；清除后 mark dirty。
- [ ] 最小化后 `is_layout_writable()` 为 false，既有 reconcile 把窗口移出 Space，`retain_managed_standins` dismiss 替身；hover/menu/pressed/pending/能力缓存一并清理。恢复（`AXWindowDeminiaturized` → `Restored`）后由既有成员对账重新加入；若仍装不下，重新生成替身并重新探测能力。
- [ ] 黄点在 hover/按下的视觉与 01 的控件簇一致；value 不额外引入平台视觉常量。
- [ ] 确定性测试：能力可用 → 派发一次 minimize 且不触发 focus/activate；禁用/不可用 → 不派发；`Minimized` 后替身 dismiss 与状态清理；超时清除并诊断；宽限期抑制该窗口的 `place/park`；恢复后重新加入/重建替身走既有路径；pointer 路径零 AX 读。
- [ ] `cargo test -p spool-domain -p spool-daemon -p spool-platform` 通过；提交前按 AGENTS.md 跑完整确定性套件（本票不跑真机）。
- [ ] 真机行为项（待人工验收）：Chrome / Telegram / Notes 替身上点黄点后真实窗口进入 Dock，替身消失；从 Dock 恢复后窗口回到 Spool 布局（仍装不下则替身重建）；无窗口写抖动、无 Space 误切。未运行前不写 PASS。

## Answer

（实现完成后填写。）
