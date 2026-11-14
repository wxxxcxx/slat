# 03: 用 WindowServer frame 验证 place 写入

**需要构建：** 当 Spool 把窗口摆到目标 frame 后，写入协议可以先用 WindowServer 事实确认是否收敛；私有快路径不可用、数据非法或窗口未变化时，退回现有 AX readback 和慢路径，用户不再因为目标应用响应慢而等待额外 AX 往返。

**阻塞于：** 01 - 建立 WindowServerAccess 并打通单窗口 frame 私有读取

**状态：** ready-for-agent

- [ ] `place` 的外部语义仍是一次立即摆放，不引入动画、隐式延迟或新的公共私有开关。
- [ ] 私有 WindowServer readback 成功且 frame 落在现有 origin/size 容差内时，跳过同一阶段的 AX frame readback。
- [ ] 私有路径返回成功但 frame 未变化时，判定为未确认并进入现有 AX readback/慢路径。
- [ ] 私有路径返回 NaN、无穷大、负尺寸或错误 window ID 时，拒绝并回退。
- [ ] WindowServer 与 AX frame 的坐标、装饰边界和取整差异在系统能力层归一化。
- [ ] `park` 和非夹取 `place` 使用相同 readback 与回退规则。
- [ ] 测试覆盖私有成功、私有无效、私有缺失、AX 回退和现有收敛测试。
- [ ] 现有测试套件全绿，且不删除测试来换取绿灯。
