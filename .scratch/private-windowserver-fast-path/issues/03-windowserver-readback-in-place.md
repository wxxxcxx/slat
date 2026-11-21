# 03: 用 WindowServer frame 验证 place 写入

Status: resolved

**需要构建：** 当 Spool 把窗口摆到目标 frame 后，写入协议可以先用 WindowServer 事实确认是否收敛；私有快路径不可用、数据非法或窗口未变化时，退回现有 AX readback 和慢路径，用户不再因为目标应用响应慢而等待额外 AX 往返。

**阻塞于：** 01 - 建立 WindowServerAccess 并打通单窗口 frame 私有读取


- [x] `place` 的外部语义仍是一次立即摆放，不引入动画、隐式延迟或新的公共私有开关。
- [x] 私有 WindowServer readback 成功且 frame 落在现有 origin/size 容差内时，跳过同一阶段的 AX frame readback。
- [x] 私有路径返回成功但 frame 未变化时，判定为未确认并进入现有 AX readback/慢路径。
- [x] 私有路径返回 NaN、无穷大、负尺寸或错误 window ID 时，拒绝并回退。
- [x] WindowServer 与 AX frame 的坐标、装饰边界和取整差异在系统能力层归一化。
- [x] `park` 和非夹取 `place` 使用相同 readback 与回退规则。
- [x] 测试覆盖私有成功、私有无效、私有缺失、AX 回退和现有收敛测试。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

- `SystemWindowWriter` 在 fast path 与 slow path 的每个 readback 阶段都先调用 `WindowWriteReadback`。
- `WindowWriteReadback` 优先读取 WindowServer frame；只有 frame 按现有 `WindowWriteTolerance.origin` / `.size` 收敛时才跳过 AX position/size readback。
- 私有 frame 缺失、窗口 ID 不符、NaN/无穷大、非正尺寸、旧 frame 或超出容差时，都回退原有 AX readback。
- `park` 继续委托 `place(clamping: false)`，因此与普通 `place` 共用同一 readback、容差和 slow-path 规则。
- 私有 frame 的已知边界检查以目标 frame 为基准，避免把写入前的旧位置误当成成功；最终成功判定仍使用原有 1pt/2pt 容差，而不是放宽后的矛盾检查容差。
- 测试覆盖私有成功跳过 AX、私有缺失回退 AX、非法/错误 ID/旧 frame、容差边界，以及既有全部收敛测试。
- `swift test --package-path .`：263 tests / 46 suites，全绿。

未覆盖：本轮没有通过第三方窗口做自动化真实写入；写协议仍由既有 AX 路径执行，WindowServer 只参与 readback。

## Comments

- 分诊（2026-11-21）：本票描述的 place 写入 readback 已被 `68312ab3`（`write-protocol-without-readback` 01 号票）删除：`SystemWindowWriter::place` 现在只发一次请求、不等 readback，`wait_for_readback` 与 `readback_agrees` 已不存在。
