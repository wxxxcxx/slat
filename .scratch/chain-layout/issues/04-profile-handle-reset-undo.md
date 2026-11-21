# 04: 分割把手、profile CLI 与 reset 撤销

Status: resolved

Blocked by: 03 - Window Chain 导航与重排命令贯通

Requires: macos-27, accessibility, input-monitoring, screen-recording

Evidence: .scratch/chain-layout/evidence-04.json

**需要构建：** 用户可以拖动 Split Handle 按相对位置调整槽位 profile，后续链整体重塑；最小尺寸只裁剪本次 frame，不写回 profile。用户还可以通过 CLI 精确设置比例、重置当前 Space 的 profile，并在尚未发生下一次 profile 修改时撤销 reset。

- [x] Split Handle 的边界 k 调整 profile[k]，拖动位置按剩余可用区域计算相对比例，后续整条链自动重新布局。
- [x] 调整后的 profile 会立即持久化，并在 daemon 重启后恢复。
- [x] 当窗口最小尺寸使目标 frame 无法容纳时，只裁剪本次实际 frame；profile、Spine Tree 比例和后续拖动基准不被最小尺寸写回污染。
- [x] `spool layout profile set <slot> <ratio>` 只在 `0 < ratio < 1` 时成功；非法 ratio 不修改内存或持久化状态。
- [x] `spool layout reset` 只重置当前 Known Space 的完整 Slot Profile，不影响其他 Space。
- [x] reset 前保存当前 Space 的完整 profile 快照；`spool layout undoReset` 可在下一次成功 profile 修改前恢复该快照并重新布局。
- [x] handle 拖动、profile set 或再次 reset 成功后旧 undoReset 快照失效；swap、insert、窗口成员变化和 daemon 重启都不伪造恢复。
- [x] 不新增 resize mode、双击修饰键方案或第 41/42 条快捷键。
- [x] domain、EngineHost、CLI contract 与真实 Split Handle probe 覆盖全链缩放、最小尺寸裁剪、非法比例、reset/undo 生命周期与重启持久化。

## Answer

已实现 Slot Profile 编辑、reset 与一次性 undoReset 的纵向切片。Split Handle 现在按扣除 split gap 后的剩余主轴长度计算比例，domain 只在 profile 真正变化时标记 handle 修改；真实窗口在拖动中不改写，MouseUp 后交互式重塑整条链并持久化。最小尺寸只约束本次实际 frame/四态选择，不写回 Slot Profile，也不成为下一次拖动基准。取消中的手势若已改变 profile，会先持久化再清理拖动状态。

RPC 与 CLI 新增 `layout profileSet`、`layout reset`、`layout undoReset` 对应能力。CLI 提供 `spool layout profile set <slot> <ratio>`、`spool layout reset` 与 `spool layout undoReset`；ratio 在 CLI 与 daemon 两侧都要求有限且满足 `0 < ratio < 1`，非法输入不改内存、树或持久化。reset 保存当前 Space 的完整 profile 快照，把所有已存槽位填为默认值，只影响当前 Known Space；undoReset 恢复一次完整快照并重新布局。成功 handle 修改、profile set 或再次 reset 会替换/清除旧快照；swap/insert/窗口成员变化不清快照；snapshot 只在内存中，daemon 重启后自然失效。未新增任何快捷键、resize mode 或修饰键方案。

验收命令均通过：

```shell
./scripts/feature-preflight --deep --json
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/build
./scripts/build-system-probe
./scripts/real-machine-regression check
```

Runtime commit: `8f8255f0c73db9fe838aa31549e19f86bf685a1d`。

真实机器验收待补：本轮按用户要求未运行 `test-system` / `real-machine-regression run`，未移动桌面窗口。新增的 `RM-PROFILE-001` conditional probe 已编译，覆盖真实横/纵 Split Handle、最小尺寸 frame、非法 ratio、reset/undo 与 daemon 重启持久化，但尚未取得真机 PASS；本票不把 deterministic、真实临时 UDS/CLI E2E、staged App 或 probe 源码写成真机行为通过。

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴复核后均无剩余高/中问题；profile probe 已拆为独立 `RM-PROFILE-001`，不与 `RM-PERF-002` 的 native drag capability 混合。
- 2026-11-22: 真机 `RM-PROFILE-001`、`test-system` 与 real-machine regression 仍待执行；相关真机验收项待补，本轮不声明 PASS。
