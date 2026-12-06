# 04: Toast 的 RefCell 双重借用回归测试与同类审计

**需要构建：** Toast 播第二条时**不再 panic**（daemon 直接用 abort 死掉），并有测试守住这类「`RefCell` 借用在 `if let`/闭包里被延长、内部又 `borrow_mut()`」的错误；同一目录下的 Focus Ring 与 Slot Grip Feedback 审计过、确认无同类写法。

**阻塞于：** 无（panic 已在 `eca30c66` 修掉，本票只要守住）

**状态：** ready-for-agent

**依据：** 真机事故：daemon `abort`，日志 `panicked at crates/spool-platform/src/overlay/toast.rs:115: RefCell already borrowed`（切 Space 触发第一条 Toast 后立刻复现）

## 事实

- 根因：`play()` 里 `if let Some(previous) = shared.borrow().current.as_ref().map(...)` 让 `RefCell` 的不可变借用活到整个 `if let` 体，体内 `shared.borrow_mut()` 于是 panic。已改成「先取 sequence 再单独 `if let`」。
- 同目录已有正确写法可参照：`overlay/focus_ring.rs` 用 `let existing = { let registry = shared.borrow(); ... }; if let Some(seq) = existing { ... }`。
- `overlay/feedback.rs:60-61` 是两次不可变 `borrow()`，安全。

## 验收标准

- [ ] 一条**能在这类写法下变红**的测试：连续 play 两条 Toast 不 panic（若平台层无法在主线程构造 AppKit 对象，就用「序列/替换语义」的纯函数级测试 + 一条源码结构断言：`overlay/*.rs` 里不得出现 `if let Some(... shared.borrow() ...)` 这类把借用延长到体内的写法）
- [ ] 审计 `overlay/{focus_ring,toast,feedback,layout,window}.rs` 与 `standin_controls/*` 是否有同类模式；有就修，没有就在回报里逐个点名确认
- [ ] `cargo test -p spool-platform` 全绿，`./scripts/check` 绿
- [ ] 不动 `focusRing`/`toast` 的行为与配置；不改 `overlay/window.rs` 的几何漏斗
