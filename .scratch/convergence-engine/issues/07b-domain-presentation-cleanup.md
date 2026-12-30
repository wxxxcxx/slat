# 07b: 删除 domain 呈现模块与 containment 三态

Status: ready-for-agent
Blocked by: 07a live daemon 切换到 Engine<MacosPlatform> 与 Presentation
Requires: none

**需要构建：** 在 live 路径已切到 Engine + Platform/Presentation 后，物理删除 domain 的 presentation / native_anim / standin / standin_controls / backdrop / overlay / layout_presentation / capture 模块与 `layout/containment.rs` / `WindowTileState` 三态判定；三态载体选择只留在 `slat-platform-macos` 内部，core/Engine 不出现三态枚举与词汇；剩余测试迁入实现包/engine 并更新 ledger、公开面与守卫。

- [ ] domain 呈现模块与 `layout/containment.rs` / `WindowTileState` 不存在；core 无三态枚举/词汇。
- [ ] 实现包持有全部三态载体选择、替身/控件/截图/呈现语义；Engine 只剩 place(phase)/hide/show 与 observe_frames。
- [ ] 相关测试迁移并记入 test ledger；workspace 依赖/公开面/守卫同步通过。
- [ ] 行为与改造前一致，相关测试与 workspace 测试通过。
