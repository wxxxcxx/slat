# 01: Floating Move 像素命令与安全几何

**需要构建：** 用户可以通过 `spool floating move --dx N --dy M` 与 `FloatingMove { dx, dy }` Local IPC 精确移动当前浮窗。移动只改变真实窗口 origin，遵守 visibleFrame 与标题栏可见性约束，并被识别为 Spool 自身几何回声，不污染布局状态或触发 Reconcile。

Blocked by: none

Requires: macos-27, accessibility

Evidence: .scratch/floating-move/evidence.json

Status: resolved

- [x] `floatingMoveStep` 的内置默认与 Bundled Default 都是 24pt；有限正数可以覆盖，非法值触发现有整份配置回退。
- [x] IPC 新增 `floatingMove` / `FloatingMove { dx, dy }`，两个参数都必须提供且必须是有限数；零值合法，非法输入在写入前整体拒绝。
- [x] generated Swift Local IPC protocol 与 Rust wire contract 同步，现有 `spool-rpc-v1` schema 标识保持一致。
- [x] CLI 提供 `spool floating move --dx N --dy M`；帮助、缺参、非法数、连接失败与 geometry outcome 输出遵循现有 CLI 约定。
- [x] Tiling Domain 或 `None` 焦点返回 `noFloatingFocus`；不可移动窗口返回明确拒绝，均不产生写入或状态变化。
- [x] 成功移动只写目标浮窗一次且只改变 origin；可在当前显示器 `visibleFrame` 容纳时完整留在其中，超大窗口仍保留至少 40pt 标题栏可见。
- [x] 显示器事实不可读、目标 frame 不可读或参数非法时整体失败，不做部分轴写入。
- [x] EngineHost scripted seam 证明 Floating Move 后 Window Chain、Slot Profile、Focus Owner、Floating Layer 栈序与 MRU 序均不变。
- [x] 强 Dirty Mark 契约：匹配的 `WindowMoved` / `WindowResized` 回声被吸收，Scheduler 无可取 Dirty Mark、Reconcile 计数不增加且没有其他窗口写入。
- [x] 反证覆盖：无关窗口的真实 `WindowMoved` 仍置脏；其他事实类型与超出抑制窗的回声不被吞掉。
- [x] 配置、domain geometry、RPC、CLI 与 EngineHost 的确定性测试通过，并在同一提交更新覆盖账本（若有测试删除或改名）。

## Answer

已实现 `FloatingMove { dx, dy }` Local IPC 与 `spool floating move --dx N --dy M` CLI。命令要求两个有限数值参数，`0/0` 为 no-op，非法参数在读取或写入前整体拒绝；无浮窗焦点返回 `noFloatingFocus`，不可移动窗口或平台拒绝返回 `refused`，不可读几何返回 `failed`。非零位移只对目标浮窗发起一次 origin-only 写入，按当前显示器 `visibleFrame` clamp，超大窗口保留至少 40pt 标题栏区域。写后 readback 区分 observed、持续 unchanged 与 unreadable，分别映射成功/平台 clamp、拒绝与失败；成功写入会登记窗口级、类型受限、有时限的 Layout Geometry Echo。

确定性测试覆盖亚像素位移、连续超大窗口移动、配置默认与回退、RPC/CLI 参数和 outcome、Swift 生成协议、失败零副作用、Window Chain/Slot Profile/Focus/Floating 顺序/MRU 不变，以及匹配几何回声吸收与无关窗口、其他事实类型、超时回声不被吞掉。规范轴无剩余高/中代码问题；规格轴除按用户要求暂缓的真机 Accessibility 证据外无行为缺口。

验收命令均通过：

```shell
./scripts/feature-preflight --json
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
./scripts/test-e2e
```

Runtime commit: `c2a92aac6b6d1a70a0e8185e9d721c8597d4ea35`.

**真机验收待执行：** 本轮按用户要求没有运行 `test-system` 或 real-machine regression，也没有移动桌面窗口。真实 AX 浮窗写入、真实 `visibleFrame` clamp 与真实几何回声抑制仍需 Accessibility 真机层次验证；本票不把 deterministic、UDS 或 staged App E2E 写成真机 PASS。

## Comments

- 2026-11-22: `w-code-review` 规范轴与规格轴完成多轮评审；修复亚像素位移被容差吞掉、超大窗口显示器归属、写后 readback 分类、失败路径 echo 预留与 settling 写路径重复后，规范轴无剩余高/中代码问题。
- 2026-11-22: 真机窗口移动路径待执行；当前只记录确定性验证结果与明确的待验收边界。
