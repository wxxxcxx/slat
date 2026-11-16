# 24: 迁移全局热键

**需要构建：** daemon 单独运行时，`init.lua` 中配置的全局热键仍能触发现有 action；键位匹配、事件消费和 tap 恢复行为不变。

Blocked by: 15, 18, 19, 20, 23

Status: resolved

- [x] session `CGEventTap` 使用配置中的 KeyChord/action，并严格匹配修饰键与虚拟键码。
- [x] 命中事件被消费；多余或缺少修饰键都不命中。
- [x] tap 被 timeout/user-input 禁用后能恢复；创建失败时仍走现有 local monitor fallback。
- [x] focus、toggle、reconcile、quit 等 action 通过同一命令入口执行，不复制业务判断。
- [x] daemon 单独运行且 App 未运行时热键有效。
- [x] 真实热键 probe 和 KeyBinding/KeyChord 配置契约完成 parity。

## Answer

- `spool-domain::KeyBindingTable` preserves configured order, keeps the first
  programmatic duplicate, and matches the complete modifier set plus virtual
  key code. Lua duplicate chords still reject the whole configuration.
- `spool-platform::GlobalHotkeyManager` owns a session `CGEventTap` and a
  local monitor. Matched key-down events are consumed, timeout/user-input
  disabling re-enables the real tap, and tap creation failure leaves the local
  monitor registered.
- `spool-daemon::hotkey_router` maps every configured action to the existing
  RPC vocabulary. The daemon feeds that request through the same
  `dispatch_value` path used by Local IPC, including the same engine and
  shutdown behavior; no hotkey-only business branch owns reconcile, focus,
  toggle, or restore decisions.
- The system probe creates a consuming session tap, verifies exact modifier and
  key matching against a downstream listen-only tap, exercises reconcile,
  directional focus, tiling toggle and quit, verifies disable/re-enable
  recovery, and runs a daemon-only scenario while no Spool App is present.
- Deterministic E2E covers Lua configuration to canonical command routing and
  the fake-backend tap-creation-failure/local-monitor fallback seam. Real event
  tap evidence is produced only by `./scripts/test-system`.
