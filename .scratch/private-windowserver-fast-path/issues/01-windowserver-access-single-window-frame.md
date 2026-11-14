# 01: 建立 WindowServerAccess 并打通单窗口 frame 私有读取

**需要构建：** 当 Spool 需要读取一个窗口的实时 frame 时，系统能力层内部可以通过统一的 WindowServer 能力入口优先读取 WindowServer 事实；私有符号缺失、数据非法或读取失败时自动回退现有 AX/CG 路径，引擎行为保持不变。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

- [ ] 私有符号探测、能力缓存和所有原始 C/CF 类型只存在于系统能力层内部。
- [ ] 至少一条真实窗口读取路径使用 WindowServer frame，失败时回退 AX/CG。
- [ ] 私有读取成功但数据非法、窗口 ID 不符或目标窗口未变化时，不把结果当作成功事实。
- [ ] 能力首次可用、降级和恢复通过诊断报告，且不会逐 tick 刷屏。
- [ ] 内部测试替身可以模拟符号存在、符号缺失、空结果、非法数据、no-op 和 AX/CG 回退。
- [ ] 引擎源码边界检查确认 Core 不出现 SLS/CGS、dlsym、CFArray 或 WindowServer connection。
- [ ] 现有测试套件全绿，且不删除测试来换取绿灯。
