# 01: 用 cfg 门控包住只存在于 debug 的 e2e seed 调用

**需要构建：** `cargo build --release -p spool-daemon --lib` 与 `cargo build --release --workspace` 通过；debug 行为与既有 e2e 完全不变；并有一条机械守卫防止再次回归。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** 实测（main `deb71888`）：`cargo build --release -p spool-daemon --lib` 有 7 个错误。

## 事实

- 报错项（全部是「release 下调用了只在 `#[cfg(debug_assertions)]` 存在的项」）：
  `e2e_drag_gate_debug_producer`（字段）、`seed_restore_probe_windows`、`seed_restore_probe_window_in_space`、`seed_focus_tree_for_e2e`、`seed_floating_tree_for_e2e`、`set_e2e_geometry_outcomes`、`e2e_geometry_outcomes`。
- 调用面在 `crates/spool-daemon/src/lifecycle/wiring.rs`（约 240-262 行）：`#[cfg(debug_assertions)]` 只包住了第一个 `if`，后面的 `if let Some(window_ids) = restore_probe_window_ids()` 与 `else if e2e_focus_tree()` / `e2e_floating_tree()` 链没有包住。
- `./scripts/build` 只跑 `cargo build -p spool --bin spool`（debug），所以日常流程从未暴露。
- 与动画路线无关：`#152`/`#155` 修复前后错误数一致（7）。

## 验收标准

- [ ] 把整条 e2e 分支（含 `restore_probe_window_ids()` 链）用同一个 `#[cfg(debug_assertions)]` 块或等价 `cfg` 门控包起来，release 下不引用任何 debug-only 项
- [ ] `cargo build --release -p spool-daemon --lib` 与 `cargo build --release --workspace` 均退出 0
- [ ] debug 下 e2e 行为不变：`./scripts/test-e2e` 退出 0
- [ ] 补一条机械守卫：`scripts/check` 里（或既有 workspace 检查脚本）加一项「release 构建 library 目标必须通过」，或退化为「不得在非 cfg 门控代码里引用 `e2e_*` / `seed_*_for_e2e`」的源码断言
- [ ] `cargo test --workspace`、`./scripts/check` 全绿

## 提示

- 不要为了过 release 把 seed 方法改成 `pub` 并在 release 下留空实现——那会把 e2e 专用代码塞进 release 二进制。
- release 下 e2e 分支应当**整段不存在**，与 `disable_desktop_io_for_e2e` 等相邻门控的写法保持一致。
