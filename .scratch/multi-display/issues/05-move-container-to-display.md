# 05: 跨屏移动窗口落到目标屏当前 Space 并按目标屏钳位

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）

Requires: multi-display

**单屏可做的部分：** 目标 Space 解析、目标链插入位置、布局使用哪块屏的 `visibleFrame`、`size → position → size` 写序、各失败 outcome 与零副作用，全部可以用两份 fake 显示器 + 记录型 writer 确定性验证；浮窗拒绝路径单屏即可验。真机验收需要双屏。

**需要构建：** `spool display move <direction|display-id> [--follow]`（`ctrl+alt+shift+h/j/k/l`）把焦点平铺容器移到目标屏**当前可见的 Space**，插到该 Space 焦点之后，按目标屏尺寸钳位；失败时返回明确 outcome，不半迁移、不回滚。本票按 spec Q6/Q7 的推荐默认实现；答复改变默认时随之修订。

- [ ] 目标是目标屏当前可见的 Space；不用 Slot 序号、不用 Space 编号偏移、不用同名 Space。
- [ ] 目标 Space 的布局用目标屏的 `visibleFrame` 计算（记录型 writer 断言目标 frame 落在目标屏坐标内）。
- [ ] 帧写入序列是 `size → position → size`，两次尺寸相同（记录型 writer 断言）。
- [ ] 插入位置是目标 Space 焦点之后；目标无焦点时追加到链尾。
- [ ] 平台 dispatch 后 2 秒回读“在目标 Space 且不在源 Space”，回读成功才提交引擎；超时返回 `failed`。
- [ ] 回读失败不尝试把窗口搬回源 Space；`--follow` 激活失败返回 `movedFollowFailed`，窗口留在目标 Space。
- [ ] 浮窗焦点返回 `requiresTilingContainer`，Space 归属、frame、Focus Owner、链与 follow 状态零变化。
- [ ] 目标屏正在显示全屏 Space 时返回明确拒绝（与 07 共用 outcome 名称），不写入任何状态。
- [ ] 真机 `RM-DISPLAY-003` 在双屏上 PASS：方向与精确 `DisplayID` 的 target/restore 都返回 `moved`，follow 后 AX focus、独占 membership 与 daemon `focusedWindowID` 一致。`待人工验收`
- [ ] 真机 `RM-DISPLAY-004` 在双屏上 PASS：两条选择器的浮窗拒绝都返回 `requiresTilingContainer` 且零副作用。`待人工验收`
- [ ] 双屏不可用时，以上两条保持未勾选，并在 `## Answer` 写明 `environment-blocked`。

## Answer

（实现与真机验收后填写。）
