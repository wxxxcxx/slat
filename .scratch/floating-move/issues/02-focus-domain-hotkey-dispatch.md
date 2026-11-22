# 02: 按 Focus Domain 分派 alt+shift+hjkl

**需要构建：** 焦点在 Floating Domain 时，`alt+shift+h/j/k/l` 每次 `KeyDown` 立即把当前浮窗移动一个配置步长；焦点在 Tiling Domain 时，同样四个 chord 保持 directional swap。`alt+f` 双向切层后 Focus Owner 立即进入目标域，用户无需额外按键。

Blocked by: 01 — Floating Move 像素命令与安全几何

Requires: macos-27, accessibility, input-monitoring

Status: claimed

- [ ] 默认四个 chord 与 action 配置保持原样，不新增、重绑定或替换用户键位。
- [ ] 热键命令在 daemon 命令解析阶段按 Focus Owner 分派：`Floating` 执行 Floating Move，`Tiling` 执行现有 directional swap，`None` 不产生写入。
- [ ] 热键分派复用 `FloatingMove` 的安全几何与 Layout Geometry Echo 语义，不建立第二套浮窗写入或 Dirty Mark 规则。
- [ ] 直接调用 `spool layout swap` 的语义不因热键分派改变；Floating Focus 下仍遵守既有 swap/no-op 行为，不会暗中变成 Floating Move。
- [ ] `h/l/k/j` 分别生成负 x、正 x、负 y、正 y 的 `floatingMoveStep` 位移；配置覆盖步长后热键立即使用新值。
- [ ] 每次逻辑 `KeyDown` 只提交一次固定步长；系统自动重复时每次重复仍只提交同样一步，没有加速、累计、KeyUp 等待或松手批量提交。
- [ ] `alt+f` 把平铺窗口移入 Floating Layer 后 Focus Owner 立即为 `floating(windowID)`，反向切回后立即为 `tiling(windowID)`；下一次方向 chord 按新域执行。
- [ ] 现有 Tiling Domain directional swap 行为与 Window Chain/Slot Profile 不变量保持，包含无邻居 no-op 回归。
- [ ] hotkey router、配置解析与 EngineHost 场景覆盖 Floating/Tiling/None 三种域、四个方向、自动重复的固定步长语义与切层后分派。
- [ ] 真实全局热键与真实 AX 浮窗写入路径按现有 input-monitoring/accessibility 真机层次验证；确定性测试不得写成真机通过。
