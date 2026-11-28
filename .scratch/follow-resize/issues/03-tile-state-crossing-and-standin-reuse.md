# 03: 三态跨越跟随与既有替身复用

**需要构建：** 拖拽把容器压过窗口最小/最大约束时，跟随行为与三态切换一致：跨入 Snapshot Proxy 预览的容器替身照常跟随新 rect（真实窗口仍不动）；拖拽前已是 Snapshot Proxy 的容器复用既有替身（不重建、不销毁），逐 tick 更新 rect；松手落地跨出 proxy 的容器先写真实窗口再撤替身，仍留在 proxy 的容器替身落到新 rect 并恢复常态刷新。用户视角：拖小到极限出现的是截图替身而非压扁的窗口，拖回来松手直接看到真实窗口。

Blocked by: 02（拖拽跟随最小闭环）

Requires: none

Status: ready-for-human（待 spec 开放问题裁决后转 ready-for-agent）

Type: task

## 验收标准（写死）

- [ ] 预览跨入 / 跨出 Snapshot Proxy 的 tick 与落地行为一致（同一预览遍历三态判断），确定性测试覆盖双向跨越。
- [ ] 拖拽前已存在的 Snapshot Proxy 替身被复用：手势期间无销毁重建（ADR-0024 场景不新增）、无重复呈现，rect 随 tick 更新。
- [ ] 拖拽前为替身、落地后回到 Normal / Centered 的窗口：先写真实 frame，成功后撤离替身；写入被拒时替身保留（与 04 的失败路径一致）。
- [ ] 最小容器尺寸钳制（`min_container_size`）在预览遍历中与落地一致，替身不出现非法尺寸。
- [ ] 真机项（登记 `待人工验收`，不在本票执行）：拖拽跨越 proxy 边界时替身形态切换无闪烁、无全空白——见 05。

## Answer

（实现后填写）

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md`、ADR-0025（替身统一截图 + 徽标）、ADR-0021（先覆盖后撤离）。
