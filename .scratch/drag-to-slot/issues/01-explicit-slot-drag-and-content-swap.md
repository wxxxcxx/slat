# 01: 显式 Slot Drag 与内容换位

**需要构建：** 用户从当前聚焦平铺 Slot 的 Spool 自有 Slot Drag Handle 开始拖动，松手在另一个平铺 Slot 时交换两个槽位的内容。其他链项、Slot Profile、槽位边界与布局几何保持不变；普通原生窗口拖动不参与该路径。

Blocked by: none

Requires: macos-27, accessibility, input-monitoring
Evidence: .scratch/drag-to-slot/evidence.json

Status: resolved

- [x] `spool-domain::presentation` 定义 Slot Drag Handle 与目标提示所需的产品视觉/interaction 值；`spool-platform` 只映射 `PresentationSpec`，不新增硬编码视觉常量。
- [x] 只有当前聚焦平铺 Slot 的 Slot Drag Handle 上的 `MouseDown` 开始手势；标题栏、应用内容、Floating Container、ignored 窗口和其他无关按下都不开始。
- [x] 手势开始时快照源 WindowID/Slot、当前 Known Space、Slot Profile 与候选 Slot/Window Interaction Rect；拖动期间不读取 live AX frame 或 size limits。
- [x] 目标只能是当前 Known Space 中除源 Slot 外的平铺 Slot；Floating、ignored 与其他 Known Space 的目标不可投放。
- [x] pointer motion 使用事件自带坐标；`MouseDown` / `MouseUp` 保持控制边界，连续 motion 的合并不跨越它们。
- [x] 有效 `MouseUp` 只交换源与目标 Slot 的窗口内容，其他链项顺序和链长不变；不得走 insert 或让后继内容顺移。
- [x] 交换前后 Slot Profile 完整相等，槽位边界、切分方向和其他 Slot 几何不变；只有源/目标窗口 frame 按各自新 Slot 调整。
- [x] Focus Owner 保持源 WindowID；提交不激活或提升目标应用，也不改变 Floating Layer 栈序/MRU。
- [x] 成功路径只执行一次 interactive layout；匹配的 Layout Geometry Echo 被吸收，不触发 settled reconcile、readback 等待或重复布局。
- [x] 松手在源 Slot、空白或无效目标时零修改、零窗口写入、零 Dirty Mark，并恢复光标与布局闸门。
- [x] EngineHost scripted 测试覆盖 Handle 入口、目标解析、内容交换、profile/geometry 不变、Focus 跟随、写入次数与 Dirty/Reconcile 反证；presentation policy 使用独立测试。
- [x] `docs/agents/command-flow.md`、相关 runbook 与覆盖账本在同一实现提交同步；删除或改名旧测试时记录可执行替代 evidence。

## Comments

- 本 ticket 只交付同 Space 的最小可用 Slot Drag；目标全览反馈、生命周期中断与旧 Drop Zone 清理分别在 02/03 完成。


## Answer

已实现同 Space 的显式 Slot Drag 与内容换位。聚焦平铺 Slot 显示 Domain presentation 定义的 Spool Slot Drag Handle；只有该 Handle 上的 Local `MouseDown` 会冻结源 WindowID/Slot、Known Space、Slot Profile、Window Chain、候选 Slot/Window Interaction Rect 与 front-to-back WindowServer rect。Motion 只使用事件坐标和冻结目标，Floating、ignored、位于目标前方的遮挡窗口及其他 Known Space 均不能投放。

有效 `MouseUp` 调用 `EngineHost` 的链内容 swap，不执行 insert；其他链项与链长不变，Focus Owner 保持源 WindowID，不激活/提升目标应用，也不改 Floating Layer 栈序/MRU。提交只调用一次 `apply_interactive_layout`，只写交换后的两个窗口，并吸收匹配的 Layout Geometry Echo。无效投放零链/profile/focus/frame 修改、零窗口写入、零 Dirty Mark，随后恢复 Arrow cursor 与 layout gate。Presentation 值全部位于 `spool-domain::presentation`，AppKit adapter 只映射显式 spec。

确定性 seam 由 `spool-domain::slot_drag` 与 `EngineHost` scripted tests 覆盖；双轴 code review 最终无剩余高/中问题。

验收命令：

```shell
./scripts/feature-preflight --deep --json       # PASS; accessibility/screen-capture/multi-space/window-space-write PASS，multi-display BLOCKED
swift -e 'import CoreGraphics; print(CGPreflightListenEventAccess())'  # true
cargo test --workspace                          # PASS
swift test --package-path .                     # PASS (15 tests / 3 suites)
./scripts/check                                # PASS
./scripts/test-fast                            # PASS
./scripts/test-contract                        # PASS
./scripts/test-e2e                             # PASS
./scripts/build                                # PASS
./scripts/real-machine-regression run --case RM-PERF-002 --json  # PASS, run 20261122T164342-17083
```

真机完整门禁未整体通过，未写成 PASS：最终 `./scripts/test-system` 在既有 floating focus fallback 断言失败（`focus fallback after losing the top float was Tiling(...)`；更早重跑还复现了 `extra modifier was not an exact-match miss`）。clean runtime commit 上的完整 core run `20261122T163859-14368` 也因既有 `RM-PERF-003` reconcile 静默性、`RM-INPUT-001` 合成热键时序和 `RM-FOCUS-001` fallback 断言失败，并因单显示器将多显示器 case 标为 BLOCKED。定向 `RM-PERF-002` 在同一 clean commit 独立 PASS，提供本次 input-monitoring 与交互写入路径的真实系统证据。

Runtime commit: `1170dc5f8a016e4e425a59622676f72693ed9537`.

- 最终双轴 review：规范轴“无剩余高/中规范问题”；规格轴“无剩余高/中规格问题”。
