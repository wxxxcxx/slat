# 12: 收拢 `SpoolOS` 模型与 adapter 契约

**需要构建：** Display、Space、Window 的值契约、窗口过滤、尺寸优先级、无 Accessibility fallback 和 daemon 事件入口形成一组明确的系统 adapter 边界行为。测试不再重复 facade，也不自测测试假实现。

**阻塞于：** 01（替换测试计数硬门）

**状态：** ready-for-agent

- [ ] Display/Space 标识、未知值、Codable 和转换边界保持覆盖。
- [ ] 窗口过滤 presets、own-process 排除和尺寸 floor 按同一契约组织。
- [ ] CG 与 AX 尺寸优先级、无 Accessibility fallback 和非标准窗口边界保持覆盖。
- [ ] daemon 的 accessory 入口、事件注册和停止清理可独立验证。
- [ ] 几何值测试移到其真实所属的值契约面，删除纯 facade 重复和假实现自测。
- [ ] `swift test` 全绿，迁移账本中对应条目完成。
