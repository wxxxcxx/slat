# 02: 槽位目标反馈与安全取消

**需要构建：** Slot Drag 进行中，用户能清楚看到源 Slot、所有有效目标 Slot 和当前 hover 目标；无效区域、取消和系统状态变化不会留下错误反馈、布局写入、串桌状态或卡住的输入闸门。

Blocked by: 01 — 显式 Slot Drag 与内容换位

Requires: macos-27, accessibility, input-monitoring, screen-recording, visual-observation
Evidence: .scratch/drag-to-slot/evidence.json

Status: ready-for-human

- [x] 源 Slot 在拖动开始时突出显示；所有有效目标 Slot 显示非遮挡轮廓，当前 hover 目标使用更强的 distinct active 状态。
- [x] 目标反馈只围绕 Slot，不使用 ADR-0015 的窗口中心 Drop Zone；Floating、ignored 和跨 Space 区域不显示可投放状态。
- [x] 反馈 overlay 不接收鼠标事件、不改变应用层级/焦点，不使用全窗口材质或模糊，不遮住槽位内容。
- [x] 在有效目标松手时才提交交换；拖回源 Slot、空白、Floating/ignored、目标列表为空或过期目标时取消。
- [x] 提交前只更新 presentation 与 gesture state，不修改 Window Chain、Slot Profile、Focus Owner、窗口 frame 或持久化状态。
- [x] Space/Visible Space、显示器、Slot Profile 或候选 Slot 在拖动期间变化时取消手势；不得用旧快照提交。
- [x] 源窗口消失、最小化、隐藏、离开当前 Window Chain，或 Stage Manager/daemon/应用生命周期中断时取消手势。
- [x] 取消和完成都会清除目标反馈、恢复普通光标并释放布局闸门；重复取消或结束事件保持幂等。
- [x] 原生标题栏、内容与文本选择拖动不显示 Slot 目标，不关闭布局闸门，不修改链，也不产生 drag Dirty Mark。
- [x] 确定性测试覆盖反馈状态转移、有效/无效松手、目标失效、源消失、生命周期中断与零副作用；presentation 值由 `PresentationSpec` 单一来源提供。
- [ ] `RM-VISUAL-003` 的人类观察验收覆盖 Handle、源 Slot、有效/hover/无效目标与取消反馈；缺少 `visual-observation` 时为 `BLOCKED`，不得写成 PASS。
- [x] 同步 command-flow、真实机器 runbook、presentation 文档与覆盖账本（若测试集合变化）。

## Comments

- 依赖 01 的内容交换与手势状态；本 ticket 不改变“两个 Slot 内容互换、槽位几何不变”的提交语义。

## Answer

已实现槽位目标反馈与安全取消，并保持 01 的提交语义不变：有效松手仍只交换源/目标 Slot 内容，Focus Owner 跟随源 WindowID，Slot Profile、槽位边界与切分方向不变，窗口 frame 随内容占位互换。

`spool-domain::presentation` 现在显式定义源 Slot 高亮、普通目标轮廓和更宽/更亮的 hover active 轮廓；`SystemInteraction` 为源与全部候选目标创建透明、border-only、`ignoresMouseEvents` 的反馈窗口，不接收点击、不激活应用、不使用材质/模糊。`SlotDragState` 生成 source/target/active 三态反馈，Floating、ignored、源 Slot 与跨 Space 候选不进入目标集合。

拖动中任一候选出现、候选或源消失/最小化、Space/Visible Space 变化、显示器变化、Stage Manager 切换或状态不可读、应用隐藏/终止、daemon shutdown、Window Chain 或 Slot Profile 失效，都会清除反馈、恢复 Arrow cursor、重新打开 Dragging gate，并禁止使用冻结快照提交。MouseUp 同样清空全部反馈；重复 MouseUp 无副作用。确定性测试覆盖源/目标/all-hover 状态、有效与无效释放、源消失、candidate/display/Space/Stage Manager/application 中断、零窗口写入、零额外 reconcile 和幂等取消。

验收命令与结果：

```shell
cargo test --workspace                         # PASS
swift test --package-path .                    # PASS (15 tests / 3 suites)
./scripts/check                                # PASS
./scripts/test-fast                            # PASS
./scripts/test-contract                        # PASS
./scripts/build                                # PASS
./scripts/test-system                          # ENVIRONMENT-BLOCKED: AX attribute AXWindows timed out
./scripts/real-machine-regression run --suite core --json  # FAIL (same AXWindows timeout), run 20261122T200313-75142
./scripts/real-machine-regression prepare RM-VISUAL-003 --json  # PREPARED, run 20261122T200717-79525
./scripts/real-machine-regression verify RM-VISUAL-003 --result blocked ...  # BLOCKED
```

初始权限探针回报 `AX 0`、`SC 0`。`RM-VISUAL-003` 因当前会话没有可用的人类 `visual-observation` 验收而保持 `BLOCKED`；没有把截图、确定性测试或系统 probe 写成人类视觉 PASS。因此本票不标记 `resolved`，等待具备 Accessibility、Screen Recording 与人类视觉观察的环境完成最后一项验收。

Runtime commit: `6f756f363cdb30365a1484fe0de961ef4099346c`.
