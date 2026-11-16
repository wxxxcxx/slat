# 11: 收拢恢复与 rescue 路径

**需要构建：** 屏内外事实进入恢复或 rescue 后，产生明确的移动、拒绝、不可寻址和计数结果。多显示器、自身 parked 窗口与窗口落地验证由同一组结果场景覆盖。

**阻塞于：** 06（建立协调器布局场景与诊断路径）

Status: resolved

- [x] 恢复只处理真正位于所有显示器之外的受管窗口。
- [x] 写入落地、系统 clamp、拒绝移动和 frame 不可读产生正确恢复结果与诊断。
- [x] 多显示器上的窗口不会被误判为屏外。
- [x] rescue 保护 Spool 自身 parked 窗口，并正确汇总 moved/refused/offscreen 计数。
- [x] 浮动窗口在 subrole 变为可读后回到树，用户保持浮动时继续留在浮动层。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

建立 `Tests/SpoolOSTests/Coordinator/CoordinatorRestoreTests.swift`，以 `CoordinatorScenario` 的同一套注入桌面驱动三个场景组：

- `Restore results`：覆盖所有显示器判定、受管成员边界、无替身的屏外窗口、系统夹帧、拒绝写入、原点未落地的读回验证与重试、隐藏应用和不可寻址辅助面。
- `Rescue results`：覆盖自身 parked 窗口保护、真实孤儿召回、跨屏屏外判定、moved/refused/offscreen/unreadable 计数，以及一条独立的 CLI 成功/失败文案契约。
- `Floating ownership`：覆盖 subrole 从不可读变为可读后回树，以及用户主动浮动在 reconciliation 后仍留在浮动层。

迁移账本：`GracefulRestoreRosterTests` 7、`GracefulRestoreTests` 5、`MultiDisplayRestoreTests` 3、`RescueOwnParkedTests` 4、`RescueTests` 6，共 25 条旧声明，替换为本 suite 的 10 条声明。`RescueTests` 的 socket 载荷形状改由 IPC 用户面覆盖；协调器结果不再重复断言同一组计数。

验证：

- 开工前 `swift test`：**403 tests / 48 suites passed**。
- TDD 红灯：先写场景测试，引用尚不存在的 `CoordinatorScenario.setDisplays/restore/rescue`，测试 target 编译失败。
- 目标 suite：**10 tests / 4 suites passed**，其中失败恢复契约覆盖 refused、originDropped、frameUnreadable 三个案例。
- 提交前 `swift test`：**388 tests / 46 suites passed**。

- 合并后的集成分支：`swift test` — **252 tests / 45 suites passed**；`scripts/test-pre-commit.sh` — **4/4 passed**。

**合并提交：** `b9feefc88c8b240f83bddd6ec3ecfe8cb72bb3f9`。
