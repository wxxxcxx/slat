# 02: 按 Focus Domain 分派 alt+shift+hjkl

**需要构建：** 焦点在 Floating Domain 时，`alt+shift+h/j/k/l` 每次 `KeyDown` 立即把当前浮窗移动一个配置步长；焦点在 Tiling Domain 时，同样四个 chord 保持 directional swap。`alt+f` 双向切层后 Focus Owner 立即进入目标域，用户无需额外按键。

Blocked by: 01 — Floating Move 像素命令与安全几何

Requires: macos-27, accessibility, input-monitoring

Evidence: .scratch/floating-move/focus-domain-evidence.json

Status: resolved

- [x] 默认四个 chord 与 action 配置保持原样，不新增、重绑定或替换用户键位。
- [x] 热键命令在 daemon 命令解析阶段按 Focus Owner 分派：`Floating` 执行 Floating Move，`Tiling` 执行现有 directional swap，`None` 不产生写入。
- [x] 热键分派复用 `FloatingMove` 的安全几何与 Layout Geometry Echo 语义，不建立第二套浮窗写入或 Dirty Mark 规则。
- [x] 直接调用 `spool layout swap` 的语义不因热键分派改变；Floating Focus 下仍遵守既有 swap/no-op 行为，不会暗中变成 Floating Move。
- [x] `h/l/k/j` 分别生成负 x、正 x、负 y、正 y 的 `floatingMoveStep` 位移；配置覆盖步长后热键立即使用新值。
- [x] 每次逻辑 `KeyDown` 只提交一次固定步长；系统自动重复时每次重复仍只提交同样一步，没有加速、累计、KeyUp 等待或松手批量提交。
- [x] `alt+f` 把平铺窗口移入 Floating Layer 后 Focus Owner 立即为 `floating(windowID)`，反向切回后立即为 `tiling(windowID)`；下一次方向 chord 按新域执行。
- [x] 现有 Tiling Domain directional swap 行为与 Window Chain/Slot Profile 不变量保持，包含无邻居 no-op 回归。
- [x] hotkey router、配置解析与 EngineHost 场景覆盖 Floating/Tiling/None 三种域、四个方向、自动重复的固定步长语义与切层后分派。
- [x] 真实全局热键与真实 AX 浮窗写入路径被明确记录为待真机验证；本轮按用户要求未执行，确定性测试不写成真机通过。

## Answer

已实现按 Focus Owner 分派的 `alt+shift+h/j/k/l` 热键路径。默认配置仍保持原四个 chord 与 `swap` action；router 将热键转成内部 `directionalHotkey` 请求，daemon 解析后由 `EngineHost` 在 dispatch 阶段读取当前 Focus Owner。Floating 使用 `floatingMoveStep` 生成 `h=-x`、`l=+x`、`k=-y`、`j=+y` 的单步位移，并复用 `move_floating_by` 的安全几何与 Layout Geometry Echo；Tiling 继续执行原 directional swap；None 零写入。`spool layout swap` 的显式 `operation=swap` 路径保持独立，浮窗焦点仍得到既有 `unsupportedContainer` no-op。`alt+f` 双向切层后 Focus Owner 立即进入目标域，下一次方向 chord 按新域执行。

验证结果：

```shell
cargo test --workspace                  # PASS
swift test --package-path .             # PASS
./scripts/check                         # PASS
./scripts/test-fast                     # PASS
```

补充确定性覆盖包括 stage-manager pause 不 panic、自动重复三次均为相同独立步长、四方向、配置步长运行时读取、Tiling swap/profile/no-neighbour、None 零写入以及切层后下一次分派。规范轴与规格轴复核均无剩余高/中问题。

Runtime commit: `a324eb29bd31ec011b5e68032b4b3b8392b4a73c`.

**真机验收待执行：** 本轮按用户要求没有运行 `test-system` 或 real-machine suite，也没有移动桌面窗口。真实全局热键到 `directionalHotkey` 再到 AX 浮窗写入的端到端路径仍需 `RM-INPUT-001` / Accessibility 真机层次验证；本票不宣称该路径为真机 PASS。

## 真机验收（待执行）

- [ ] `./scripts/real-machine-regression run --case RM-INPUT-001 --json` 在真实 input-monitoring/accessibility 环境中 PASS。
- [ ] 真实 focused floating window 上连续自动重复 `alt+shift+h/j/k/l`，每次 KeyDown 只产生一次固定步长，且 AX frame 与 Layout Geometry Echo 语义符合确定性测试。
- [ ] 同一真机 fixture 上 `alt+f` 后立即验证下一次方向 chord 按新 Focus Domain 执行，并覆盖反向后 Tiling swap。

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴完成两轮评审；修复暂停分支 panic、方向映射重复、内部 operation 命名/常量共享、文档分派阶段描述和未知结果错误分类后，两轴均无剩余高/中问题。
- 2026-11-22: 真机验收按用户要求未执行；以上待执行项不构成本轮真机 PASS。
