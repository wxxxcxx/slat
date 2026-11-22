# 03: 原生拖动隔离与旧 Drop Zone 清理

**需要构建：** 普通原生窗口、内容、文本与标签拖动继续完全归应用和 macOS 所有；旧 ADR-0015 的 Swap Candidate、Drop Zone、原生拖动 arm 与目标窗口反馈路径不再存在，真机证据同时证明新 Slot Drag 与原生拖动两条路径互不干扰。

Blocked by: 01 — 显式 Slot Drag 与内容换位; 02 — 槽位目标反馈与安全取消

Requires: macos-27, accessibility, input-monitoring, chrome, visual-observation

Status: ready-for-agent

- [ ] 删除或停用 ADR-0015 遗留的 Swap Candidate、固定 Drop Zone、原生窗口移动 arm、stand-in drag arm 与相应目标窗口 overlay 路径；没有其他消费者的旧类型/呈现常量一并删除。
- [ ] Spool 不启动 `NSDraggingSession`，不 consume、rewrite 或 replay 原生鼠标事件，也不使用实时全局指针位置补写事件坐标。
- [ ] 普通无修饰标题栏拖动保持原生，不启动 Slot Drag、不显示 Slot 目标、不改变 Window Chain/Profile/Focus、不产生 drag Dirty Mark。
- [ ] 应用内容拖动、文本选择与 Chrome 标签转移保持原生；Spool 不关闭布局闸门、不激活其他应用，也不把 Chrome 标签转移误记为 Slot Drag。
- [ ] Slot Drag 仍只从 Slot Drag Handle 开始；普通原生拖动即使经过其他 Slot，也不会被 arm、提交或取消。
- [ ] `RM-INPUT-001` 继续 PASS，严格验证原生标题栏/内容拖动 pass-through 且无旧 Drop Zone UI。
- [ ] 新增 `RM-INPUT-002` 在真实生产 daemon 与 helper 窗口上验证 Slot Drag 有效交换、Focus 跟随、Slot Profile 不变和一次 interactive layout；失败或缺少 profile 时不得写成 PASS。
- [ ] `RM-VISUAL-004` 由人类在真实 Chrome 标签转移中确认没有 Spool Slot Drag 目标或旧 Drop Zone 反馈；未执行时保持 `UNVERIFIED`/`BLOCKED`。
- [ ] 删除/改名旧 drag、Drop Zone、probe 与 e2e 测试时同步更新 `.scratch/rust-core-rewrite/test-ledger.toml`，为每项失去的覆盖写出可执行替代 evidence。
- [ ] command-flow、real-machine runbook、ADR/GLOSSARY 引用与当前测试入口同步；实现提交、deterministic、contract、E2E、system 与真机 evidence 分层记录，不混写。

## Comments

- 本 ticket 是输入边界与旧契约的 closeout；它不实现跨 Space、跨显示器或 Tiling/Floating 互拖。
