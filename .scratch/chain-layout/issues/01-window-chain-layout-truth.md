# 01: Window Chain 成为布局真值并持久化 Slot Profile

Status: resolved

Blocked by: none

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/chain-layout/evidence.json

**需要构建：** 用户看到的多窗口平铺由 Window Chain + Slot Profile 唯一决定。每个 Known Space 独立保存有序窗口链与槽位比例，Spine Tree 只作为每趟布局临时计算结构；新窗口插到焦点窗口之后，焦点跟随，默认按 `1/φ` 分布，并且 profile 在 daemon 重启后恢复而窗口顺序不恢复。

- [x] 每个 Known Space 的平铺真值是有序 Window Chain 加 Slot Profile；不存在另一份可编辑 Container Tree 状态或长期双写路径。
- [x] Spine Tree 每个布局趟次从链与 profile 临时重建，第 i 个窗口位于第 i 层，按深度交替使用 Horizontal/Vertical split。
- [x] 第 k 层主轴比例取 profile[k]，默认 `1/φ ≈ 0.618`；Spine Tree 的 ratio 由 `profile[k] / (1 - profile[k])` 派生，profile 不绑定窗口身份。
- [x] 单窗口铺满可用区域；2、3、5 个窗口的目标 frame 和交替方向有确定性测试。
- [x] 新窗口插到当前焦点窗口之后，并立即获得焦点；没有平铺焦点时按链初始化规则落位。
- [x] 同一轮多个新窗口先按 First Seen Sequence 排序，序号相同则保持桌面快照顺序。
- [x] profile 按 Known Space 隔离，新增槽位缺省补 `1/φ`，关闭窗口不删除槽位比例。
- [x] 只有符合 AXSubrole、resizable、标题栏与非 sheet/modal 白名单的窗口进入 Window Chain。
- [x] Profile Store 只持久化 `SpaceId -> Slot Profile`，不持久化 WindowID、链顺序、焦点、浮动层或 Layout Memory。
- [x] Profile Store 使用原子写入；文件缺失、不可读或内容非法时使用默认 profile、产生诊断，并保证 daemon 仍可启动。
- [x] daemon 重启后同一 Known Space 的 profile 恢复，桌面重新发现的窗口按新会话顺序建立链，不恢复旧窗口顺序。
- [x] EngineHost + scripted desktop 的端到端测试证明新窗口落位、同轮排序、焦点跟随、多 Space profile 隔离与重启恢复；纯几何测试证明 Spine Tree 与目标 frame。
- [x] 旧的可编辑树真值和相关测试在本次切片内被替换或删除，覆盖账本记录了可执行替代 evidence。

## Answer

已实现 Window Chain + Slot Profile 为每个 Known Space 的唯一平铺真值。`KnownSpaceState` 不再持有可编辑或跨趟次的 Container Tree；布局、状态投影与交互均从链和 profile 临时构建 Spine Tree。新窗口按 `firstSeenSeq` 稳定排序并插入当前焦点之后，焦点跟随最后加入窗口；资格过滤要求 exact standard subwindow subrole、resizable、titlebar，并排除 hidden/minimized/fullscreen/sheet-like 窗口。

Profile Store 位于用户配置旁，JSON 只含 `SpaceId -> ratios`，使用同目录临时文件 + atomic rename；缺失、不可读或非法内容会回退默认 profile 并产生诊断，不阻止 daemon 启动。Split Handle 的既有编辑入口已改写为 Slot Profile 修改，并在 mouse-up 后立即持久化。

验收命令均通过：

```shell
./scripts/feature-preflight --json
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
```

Runtime commit: `2031fab7861b635b3bb5c9e3497b064b1cce1d8e`。

真机套件 `test-system` / `real-machine-regression` 本轮按用户要求未运行，桌面窗口未移动；因此本答案只证明 deterministic、contract、fast/e2e 与脚本化桌面层，不声明真机 PASS，真机回归待补。

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴最终均无剩余高/中问题。
- Native drag-to-swap、Drop Zone 与 overlay 验收已按 ADR-0017/spec 首期范围从 daemon、real probe、runner/runbook 移除；`RM-DRAG-001` 删除，相关覆盖在 ledger 中标记为 `coverage_retained = false` 并记录原因。
- 真机验收仍待执行；本轮明确不移动桌面窗口，不把 deterministic 测试写成真机通过。
