# 01: Engine Loop 单周期调度与 loopHz

Status: resolved

Blocked by: none

Requires: none

Evidence: .scratch/engine-loop/evidence-runtime.json

**需要构建：** daemon 使用单一 Engine Loop 消费异步事实。每个 Loop 先吸收当前输入，再合并连续 pointer motion，随后检查一次 Dirty Mark；Gate 开放时在当前 Loop 内完成一次 reconcile。用户可以用 `loopHz` 配置目标频率，默认 60Hz；Loop 超时不补帧、不拆分 reconcile、不产生跨周期 continuation。

- [x] pointer、AX、系统通知、Local IPC 和后台 worker 只向输入队列提交值，不在来源 callback 内直接修改 Container Tree 或执行 reconcile。
- [x] Engine Loop 在 AppKit 主线程执行，并保持“drain inputs → coalesce pointer motion → update facts → check dirty → reconcile when allowed → present → schedule next”的阶段顺序。
- [x] 同一 Loop 内连续 MouseMoved/MouseDragged 只保留最后一个位置；MouseDown/MouseUp 永不合并，且保持相对顺序。
- [x] 非 pointer 输入不能被连续的 pointer motion 合并跨越或吞掉。
- [x] 每个 Engine Loop 最多消费一次当前 Dirty Mark；没有 Dirty Mark 时不执行 reconcile。
- [x] Gate 关闭时保留 Dirty Mark，并在后续可执行的 Engine Loop 中处理。
- [x] `loopHz` 默认 60，接受 1–120 的整数；零、负数、小数、超过上限和非数字配置被拒绝。
- [x] 当前 Loop 按时完成时，下一次安排在上一 deadline 加目标间隔；当前 Loop 超时时，下次在当前工作完成后开始，不生成 catch-up backlog。
- [x] 一次 reconcile 必须在一个 Engine Loop 内完整执行，不得拆成多个 Loop 或后台 continuation。
- [x] Drag to Swap、split handle、stand-in、focus backdrop、Manual Reconcile、DirtyReason 和 Gate 语义不改变。
- [x] 配置与 daemon Engine Loop 行为测试覆盖默认值、范围校验、pointer 合并、Dirty Mark 单次消费、Gate 保留和无补帧调度。

## Answer

Ticket 01 已打通 daemon 单一 Engine Loop：所有异步来源只向主线程输入队列提交值；Loop 在 AppKit 主线程 drain 当前输入，连续 `MouseMoved`/`MouseDragged` 合并为最后一个坐标，`MouseDown`/`MouseUp` 与非 pointer 输入保持边界和顺序，随后通过每 Loop 唯一的 Loop Boundary 检查一次 Dirty Mark 并在同一 Loop 内完成现有 reconcile。Snapshot worker 只在后台读取窗口事实并截图；需要 resize 时发出请求值，由同一 Engine Loop/AppKit 主线程执行 `WindowWriter::place` 并通过请求-回执让 worker 继续截图。`loopHz` 默认 60，配置解析只接受 1–120 整数。下一次 deadline 使用 `max(previous_deadline + interval, finished_at)`，超时不补帧且不产生 backlog。

验证：`cargo test -p spool-config parse::tests`、`cargo test -p spool-daemon engine_loop::tests`、`cargo test -p spool-daemon engine_host::tests`、`cargo test -p spool-domain`、`cargo check --workspace --all-targets`、`swift test --package-path .`、`./scripts/check-ledger --worktree`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e` 与 `./scripts/build` 均 PASS。真实机 Engine Loop/status evidence 留给 ticket 03，本票未声明真机通过。
