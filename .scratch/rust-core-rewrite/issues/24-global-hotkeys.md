# 24: 迁移全局热键

**需要构建：** daemon 单独运行时，`init.lua` 中配置的全局热键仍能触发现有 action；键位匹配、事件消费和 tap 恢复行为不变。

Blocked by: 15, 18, 19, 20, 23

Status: ready-for-agent

- [ ] session `CGEventTap` 使用配置中的 KeyChord/action，并严格匹配修饰键与虚拟键码。
- [ ] 命中事件被消费；多余或缺少修饰键都不命中。
- [ ] tap 被 timeout/user-input 禁用后能恢复；创建失败时仍走现有 local monitor fallback。
- [ ] focus、toggle、reconcile、quit 等 action 通过同一命令入口执行，不复制业务判断。
- [ ] daemon 单独运行且 App 未运行时热键有效。
- [ ] 真实热键 probe 和 KeyBinding/KeyChord 配置契约完成 parity。
