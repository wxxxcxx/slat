# 01: S1 删除死 semantic 模块

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 删除 `crates/slat-daemon/src/semantic/` 整个目录及 `crates/slat-daemon/src/lib.rs` 的 `mod semantic;`。若删除测试身份，按 `docs/agents/issue-tracker.md` 更新 `.scratch/rust-core-rewrite/test-ledger.toml`，指向现有 core/engine 测试作为替代 evidence。不改 S2 及 S3+ 的文件。

- [x] `test ! -d crates/slat-daemon/src/semantic && echo semantic-removed` → 输出 `semantic-removed`
- [x] `rg -n '^mod semantic;' crates/slat-daemon/src/lib.rs` → 无输出
- [x] `rg -n 'crate::semantic|semantic::' crates/slat-daemon/src`（排除刚删除的 semantic 目录）→ 无生产引用
- [x] `cargo test --workspace` → 全部 `test result: ok`，退出 0
- [x] `./scripts/check` → 退出 0
- [x] 每票独立提交，提交信息标注 `S1`；不修改实现范围外文件

## Answer

实现提交：`f2de8aa0dfdc317466dc40c7ad6612f84f2681e0`（`S1: remove dead semantic module`；其后仅追加本 ticket 的 Answer 提交）。

修改文件：
- 删除 `crates/slat-daemon/src/semantic/` 整个目录（10 个文件，含 13 条 Rust 测试）。
- `crates/slat-daemon/src/lib.rs`：删除 `mod semantic;` 及其专属 `#[cfg_attr(not(test), allow(dead_code))]` 与注释。
- `.scratch/rust-core-rewrite/test-ledger.toml`：在 `layoutconvergencetests-1` 的 `replacement` 中登记 13 条被删 Rust 测试身份，并指向现有 core/engine/daemon 测试套件（`slat-core` protocol action/floating/maximize tests、`slat-engine` ledger tests、`slat-daemon` engine_host window_actions/fullscreen/control/floating/maximize/space/world_facts/focus tests）。
- `.scratch/daemon-slimming-s1-s2/issues/01-s1-delete-semantic.md`：本 ticket。

实际命令输出：
- `test ! -d crates/slat-daemon/src/semantic && echo semantic-removed`：
  ```
  semantic-removed
  ```
- `rg -n '^mod semantic;' crates/slat-daemon/src/lib.rs`：
  ```
  （无输出，退出码 1）
  ```
- `rg -n 'crate::semantic|semantic::' crates/slat-daemon/src`：
  ```
  （无输出，退出码 1）
  ```
- `cargo test --workspace`：退出码 0；共 27 条 `test result:` 汇总行，全部为 `ok`、0 failed（如 `930 passed; 0 failed`、`471 passed; 0 failed`、`466 passed; 0 failed`、`99 passed; 0 failed`、`96 passed; 0 failed`、`92 passed; 0 failed`、`67 passed; 0 failed`、`57 passed; 0 failed`、`10 passed; 0 failed`、`9 passed; 0 failed`、`8 passed; 0 failed`、`6 passed; 0 failed`、`4 passed; 0 failed`、`3 passed; 0 failed` ×2、`1 passed; 0 failed`、`0 passed; 0 failed` ×11）。
- `./scripts/check`：退出码 0；输出含 `workspace checks passed`、`document contracts passed`、`Generated Swift IPC contract is current.`、`14 hook test(s) passed.`。

## Comments

- S1 review fix：test-ledger replacement 已从宽泛文件/目录细化到 test-level。13 条被删 `crates/slat-daemon/src/semantic/...::old_test` 全部逐条映射到现有 core/engine/daemon 测试身份（共 79 个 `crates/...::test_name` 引用，均在对应文件中以 `#[test]` 验证存在）；本次提交 `62d79cc31bf5005a10df3dc0a55dd7e69b018e1f`（`S1: refine semantic test-ledger replacements`）。命令实际输出：`./scripts/check-ledger --worktree` → `@Test declarations: 15 -> 15`、`migration ledger updated with replacement evidence`（退出 0）；`./scripts/check` → 退出 0（`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed.`）。未修改生产代码或 S2 文件。
