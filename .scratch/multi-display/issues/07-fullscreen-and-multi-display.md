# 07: 原生全屏只接管一块屏，其余屏继续平铺

Status: ready-for-human

Blocked by: 01（归属显示器只有一条推导规则）、04（焦点显示器命令在多屏下的语义）

Requires: multi-display

**单屏可做的部分：** 用两份 fake 显示器，让 B 屏的当前 Space 是 `FullscreenApp` 种类：断言 B 屏的全屏窗口不进任何平铺树、A 屏仍照常布局、`focusDisplay` 指向 B 时只移指针、跨屏移动到 B 时被拒绝且零副作用。全部是确定性测试，单屏即可写。真机需要双屏确认全屏画面与另一块屏的平铺能同时存在。

**需要构建：** 一块屏进入原生全屏 Space 时，只有那块屏进入“不接管”状态；另一块屏的对账、布局、把手与焦点全部继续工作。全屏屏既不是跨屏移动的目标，也不是可激活的焦点目标。本票按 spec Q8/Q11 的推荐默认实现；答复改变默认时随之修订。

- [ ] 全屏 Space（`SpaceType::FullscreenApp`）上的窗口被忽略，不进 Window Chain 或 Floating Layer。
- [ ] 一块屏显示全屏 Space 时，其余屏的 Visible Space 照常 adopt + reconcile + apply layout（fake 双屏断言 A 屏布局仍执行）。
- [ ] 不因一块屏的全屏而全局暂停引擎；暂停只来自用户开关与 Stage Manager。
- [ ] `focusDisplay` 指向正在显示全屏 Space 的屏时只移指针，不把引擎当前 Space 指向该全屏 Space。
- [ ] `moveContainerToDisplay` 的目标屏正在显示全屏 Space 时返回明确拒绝（outcome 名称与 05 共用：`targetSpaceFullscreen`），Space 归属、frame、Focus Owner 零变化。
- [ ] 全屏 Space 出现/消失只改变该屏的 Space 条与 `alt+N` 解析；退出全屏后窗口按既有解绑规则重新纳管。
- [ ] 新增双屏确定性测试覆盖以上六条；真机需登记一条双屏 case（建议 `RM-DISPLAY-006`，全屏与多屏共存），登记前本票不得声称真机通过。
- [ ] 双屏不可用时真机验收保持未勾选，并在 `## Answer` 写明 `environment-blocked`。

## Answer

（实现与真机验收后填写。）
