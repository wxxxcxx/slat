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

- [x] 一条**能在这类写法下变红**的测试：连续 play 两条 Toast 不 panic（若平台层无法在主线程构造 AppKit 对象，就用「序列/替换语义」的纯函数级测试 + 一条源码结构断言：`overlay/*.rs` 里不得出现 `if let Some(... shared.borrow() ...)` 这类把借用延长到体内的写法）
- [x] 审计 `overlay/{focus_ring,toast,feedback,layout,window}.rs` 与 `standin_controls/*` 是否有同类模式；有就修，没有就在回报里逐个点名确认
- [x] `cargo test -p spool-platform` 全绿，`./scripts/check` 绿
- [x] 不动 `focusRing`/`toast` 的行为与配置；不改 `overlay/window.rs` 的几何漏斗

## 完成记录

- **实现：** `ToastRegistry::play` 里「退役在途 Toast」的三行抽成 `ToastRegistry::retire_in_flight`，`play` 调它；`Toast._delegate` 改为 `Option`（`play` 永远填 `Some`，`None` 只给 layer-free 测试，不排动画所以没有悬空弱引用）。
- **回归测试**（`overlay/toast.rs` 的 `mod tests`）：`retiring_an_in_flight_toast_does_not_double_borrow`、`three_replacements_in_a_row_keep_one_toast`、`retiring_with_nothing_in_flight_is_a_no_op`、`a_late_delegate_for_a_replaced_toast_keeps_the_newer_one`。`.delegate` 为 `None`、`CATextLayer` 不挂树，所以测试不需要 AppKit 主线程；`retire_in_flight` 正是 `play` 在画第二条之前调用的同一函数。
- **变红验证（实测）：** 把 `retire_in_flight` 临时改回旧的单行 `if let Some(previous) = shared.borrow()…`，`cargo test -p spool-platform --lib overlay::toast` 报 `panicked at toast.rs:116: RefCell already borrowed`（与事故消息一致），两条测试 FAILED；恢复后全绿。
- **源码结构断言**（`overlay/tests.rs`）：`no_overlay_refcell_borrow_is_taken_in_a_conditional_scrutinee`，按文件逐行检查 12 个 overlay 生产文件（含 `mod.rs`），`if let` / `while let` / `match` 头部不得出现 `.borrow()` / `.borrow_mut()`；断言消息带文件名与行号。实测插入违例后报告 `focus_ring.rs:127`。
- **审计（逐个点名）：**
  - `overlay/toast.rs`：修复点；`let sequence = { let registry = shared.borrow(); … }` 块作用域；delegate 用 `try_borrow_mut` 早退；`clear` / `active_count` 单次借用。无同类写法。
  - `overlay/focus_ring.rs`：`let existing = { let registry = shared.borrow(); … }`（:127），sequence 列表先 `collect::<Vec<_>>()`（:139）再循环 `borrow_mut()`（:145），块作用域。无同类写法。
  - `overlay/feedback.rs`：:60-61 两次不可变 `borrow()` 在块内、块以克隆值结束；:34-35 / :39-40 是顺序 `borrow_mut()` 语句。无同类写法。
  - `overlay/layout.rs`、`overlay/window.rs`：全文件没有任何 `.borrow()` / `.borrow_mut()` 调用（`window.rs` 只声明 `Rc<RefCell<..>>` 字段，借用都发生在 `toast.rs` / `focus_ring.rs`）。
  - `overlay/{affinity,divider,facts,panel,split,surface,mod}.rs`：零 RefCell 借用。
  - `standin_controls/{band,layers,mod}.rs`：全目录零 `RefCell` 出现，不存在同类写法（目录仍在，`ls crates/spool-platform/src/standin_controls/` 可见）。
- **门禁：** `cargo test -p spool-platform` 394 passed；`cargo fmt --all --check` exit 0；`./scripts/check` exit 0；`cargo clippy -p spool-platform --all-targets` exit 0（advisory 警告中无本 diff 文件）。
- **真机项：** `RM-VISUAL-005`（Toast scenes, replacement, and click pass-through）为 `human-required`，登记为 `待人工验收`（未运行，未勾选）：本票只加确定性回归，连替观感仍需人类在临时 daemon 上确认。
- **未更强的原因：** 「主线程真 play 两条」需要 `harness = false` 的 main 线程 target（仓库只有 `tests/standin_first_present_band.rs` 一个同类，且会创建真实 AppKit 窗口/桌面资源），与 ticket「不跑真机」冲突；因此用 layer-free 运行时测试（调的是 `play` 真正调用的同一函数）+ 源码结构断言。
