# 04: 分割把手、profile CLI 与 reset 撤销

Status: ready-for-agent

Blocked by: 03 - Window Chain 导航与重排命令贯通

Requires: macos-27, accessibility, input-monitoring, screen-recording

**需要构建：** 用户可以拖动 Split Handle 按相对位置调整槽位 profile，后续链整体重塑；最小尺寸只裁剪本次 frame，不写回 profile。用户还可以通过 CLI 精确设置比例、重置当前 Space 的 profile，并在尚未发生下一次 profile 修改时撤销 reset。

- [ ] Split Handle 的边界 k 调整 profile[k]，拖动位置按剩余可用区域计算相对比例，后续整条链自动重新布局。
- [ ] 调整后的 profile 会立即持久化，并在 daemon 重启后恢复。
- [ ] 当窗口最小尺寸使目标 frame 无法容纳时，只裁剪本次实际 frame；profile、Spine Tree 比例和后续拖动基准不被最小尺寸写回污染。
- [ ] `spool layout profile set <slot> <ratio>` 只在 `0 < ratio < 1` 时成功；非法 ratio 不修改内存或持久化状态。
- [ ] `spool layout reset` 只重置当前 Known Space 的完整 Slot Profile，不影响其他 Space。
- [ ] reset 前保存当前 Space 的完整 profile 快照；`spool layout undoReset` 可在下一次成功 profile 修改前恢复该快照并重新布局。
- [ ] handle 拖动、profile set 或再次 reset 成功后旧 undoReset 快照失效；swap、insert、窗口成员变化和 daemon 重启都不伪造恢复。
- [ ] 不新增 resize mode、双击修饰键方案或第 41/42 条快捷键。
- [ ] domain、EngineHost、CLI contract 与真实 Split Handle probe 覆盖全链缩放、最小尺寸裁剪、非法比例、reset/undo 生命周期与重启持久化。
